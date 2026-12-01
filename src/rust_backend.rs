use crate::case::Case;
use crate::codegen::{CodegenConfig, CodegenSelection};
use crate::process::{
    OUTPUT_LIMIT, ProcessOutput, ProcessStatus, run_command, run_command_sampled_group,
    run_command_sampled_group_with_budget, run_command_with_budget,
};
use crate::storage::StorageBudget;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RustBackend {
    Rustc,
    RaJit,
    Rustd,
    CgClif,
    CgGcc,
}

impl RustBackend {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Rustc => "rustc",
            Self::RaJit => "ra-jit",
            Self::Rustd => "rustd",
            Self::CgClif => "cg-clif",
            Self::CgGcc => "cg-gcc",
        }
    }

    /// Cargo plugin and adjacent tools for a daemon build.
    pub fn daemon_tools(self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::RaJit => Some(("cargo-ra-jit", &["ra-jit", "ra-jit-rustc"])),
            Self::Rustd => Some((
                "cargo-rustd",
                &["rustd", "rustd-rustc", "rustd-rustc-first"],
            )),
            Self::Rustc | Self::CgClif | Self::CgGcc => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RustRun {
    pub build: ProcessOutput,
    pub execution: Option<ProcessOutput>,
    pub backend_verified: bool,
    pub evidence: String,
    pub preparation: Option<RustPreparation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RustPreparation {
    pub archive: PathBuf,
    pub build: ProcessOutput,
    pub ready: bool,
    pub elapsed_ns: u64,
}

/// Callers can distinguish absent tools from compiler errors with an anyhow downcast.
#[derive(Debug)]
pub struct UnavailableTool {
    pub tool: String,
    pub detail: String,
}

impl std::fmt::Display for UnavailableTool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = if self.detail.trim().is_empty() {
            format!("The tool {} is unavailable", self.tool)
        } else {
            format!(
                "The tool {} is unavailable. {}",
                self.tool,
                self.detail.trim()
            )
        };
        write!(formatter, "{}", crate::validation::sentence(detail))
    }
}

/// A detail that is absent leaves no trailing colon.
#[test]
fn an_absent_tool_detail_leaves_no_colon() {
    let bare = UnavailableTool {
        tool: "0.0.0-nope".to_owned(),
        detail: String::new(),
    };
    assert_eq!(bare.to_string(), "The tool 0.0.0-nope is unavailable.");
    let named = UnavailableTool {
        tool: "rustc".to_owned(),
        detail: "No executable named rustc exists on PATH".to_owned(),
    };
    assert_eq!(
        named.to_string(),
        "The tool rustc is unavailable. No executable named rustc exists on PATH."
    );
}

impl std::error::Error for UnavailableTool {}

#[derive(Debug)]
pub struct CompilerSetupTimeout {
    pub stage: &'static str,
    pub evidence: PathBuf,
}

impl std::fmt::Display for CompilerSetupTimeout {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Compiler setup timed out during {}. The evidence sits under {}.",
            self.stage,
            self.evidence.display()
        )
    }
}

impl std::error::Error for CompilerSetupTimeout {}

#[derive(Debug)]
pub struct CompilerStorageStop {
    pub evidence: PathBuf,
    pub detail: String,
}

impl std::fmt::Display for CompilerStorageStop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "The storage limit stopped the command: {}. The evidence sits under {}.",
            storage_cause(&self.detail),
            self.evidence.display()
        )
    }
}

impl std::error::Error for CompilerStorageStop {}

/// The cause without the internal bracket or a trailing full stop.
pub fn storage_cause(text: &str) -> String {
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("[compiler-lab: ")
        .and_then(|rest| rest.strip_suffix(']'))
        .map(str::trim)
        .unwrap_or(trimmed);
    let inner = inner
        .strip_prefix("The storage budget stopped the command: ")
        .or_else(|| inner.strip_prefix("Storage limit reached: "))
        .map(str::trim)
        .unwrap_or(inner);
    let cause = inner.trim_end_matches('.').trim_end();
    if cause.is_empty() {
        "the storage budget stopped the command".to_owned()
    } else {
        cause.to_owned()
    }
}

#[test]
fn a_storage_cause_drops_the_internal_bracket() {
    assert_eq!(
        storage_cause("[compiler-lab: Storage limit reached: used 1 byte]\n"),
        "used 1 byte"
    );
    assert_eq!(storage_cause("a plain cause\n"), "a plain cause");
    assert_eq!(
        storage_cause("\n"),
        "the storage budget stopped the command"
    );
}

#[derive(Clone, Copy)]
struct BuildRequest<'a> {
    workspace: &'a Path,
    manifest: &'a Path,
    binary: &'a str,
    backend: RustBackend,
    opt_level: u8,
    arguments: &'a [String],
    locked: bool,
    execute: bool,
}

pub struct RustRunner {
    root: PathBuf,
    toolchain: String,
    timeout: Duration,
    path: OsString,
    run_path: OsString,
    cargo: PathBuf,
    rustc: PathBuf,
    cc: PathBuf,
    linker: PathBuf,
    cxx: Option<PathBuf>,
    host: String,
    sequence: u64,
    prepared_projects: BTreeSet<PathBuf>,
    storage_budget: Option<StorageBudget>,
    sample_group_rss: bool,
    codegen: CodegenConfig,
    frontend_jobs: Option<u32>,
    incremental: bool,
    timings: bool,
    clif_selection: Option<CodegenSelection>,
    gcc_selection: Option<CodegenSelection>,
}

fn encoded_rustflags(opt_level: u8, frontend_jobs: Option<u32>, linker: &Path) -> String {
    let mut encoded = format!("-Copt-level={opt_level}");
    encoded.push('\x1f');
    encoded.push_str(&format!("-Clinker={}", linker.display()));
    if let Some(jobs) = frontend_jobs {
        encoded.push('\x1f');
        encoded.push_str("-Zunstable-options");
        encoded.push('\x1f');
        encoded.push_str(&format!("--jobs-frontend={jobs}"));
    }
    encoded
}

impl RustRunner {
    pub fn new(root: &Path, toolchain: &str, timeout: Duration) -> Result<Self> {
        ensure!(!toolchain.is_empty(), "toolchain must not be empty");
        ensure!(!timeout.is_zero(), "process timeout must be positive");
        let root = root.join("rust-workspaces");
        fs::create_dir_all(&root).with_context(|| format!("cannot create {}", root.display()))?;
        let root = root.canonicalize()?;
        let path = tool_path()?;
        let cargo = executable("cargo", &path)?;
        let rustup = executable("rustup", &path)?;
        let mut which = Command::new(rustup);
        clean_environment(&mut which, &path);
        which.args(["which", "--toolchain", toolchain, "rustc"]);
        let description = describe(&which);
        let output = run_command(&mut which, timeout)?;
        save_json(&root.join("rustc-selection.json"), &output)?;
        fs::write(root.join("rustc-selection-command.txt"), description)?;
        if output.status == ProcessStatus::Timeout {
            return Err(CompilerSetupTimeout {
                stage: "Rustup toolchain selection",
                evidence: root.join("rustc-selection.json"),
            }
            .into());
        }
        if output.status != ProcessStatus::Success {
            return Err(UnavailableTool {
                tool: format!("rustc +{toolchain}"),
                detail: format!(
                    "{}\n{}\nThe evidence sits under {}.",
                    output.stdout,
                    output.stderr,
                    root.display()
                ),
            }
            .into());
        }
        let rustc = PathBuf::from(output.stdout.trim());
        ensure!(
            rustc.is_absolute() && is_executable(&rustc),
            "rustup returned an invalid rustc path: {}",
            rustc.display()
        );
        let mut version = Command::new(&rustc);
        clean_environment(&mut version, &path);
        version.arg("-vV");
        let output = run_command(&mut version, timeout)?;
        save_json(&root.join("rustc-version.json"), &output)?;
        if output.status == ProcessStatus::Timeout {
            return Err(CompilerSetupTimeout {
                stage: "rustc metadata",
                evidence: root.join("rustc-version.json"),
            }
            .into());
        }
        ensure!(
            output.status == ProcessStatus::Success,
            "rustc metadata failed: {}",
            output.stderr
        );
        let host = output
            .stdout
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .context("rustc metadata has no host target")?
            .to_owned();
        ensure!(
            !host.is_empty() && !host.contains(['/', '\\']),
            "invalid rustc host target"
        );
        let cc = c_compiler("CC", "cc", &path)?;
        let linker = c_compiler("LINKER", "cc", &path)?;
        let cxx = cxx_compiler(&path)?;
        let run_path = runner_tool_path(&rustc, &cc, &linker, cxx.as_deref())?;
        Ok(Self {
            root,
            toolchain: toolchain.to_owned(),
            timeout,
            path,
            run_path,
            cargo,
            rustc,
            cc,
            linker,
            cxx,
            host,
            sequence: 0,
            prepared_projects: BTreeSet::new(),
            storage_budget: None,
            sample_group_rss: false,
            codegen: CodegenConfig::default(),
            frontend_jobs: None,
            incremental: false,
            timings: false,
            clif_selection: None,
            gcc_selection: None,
        })
    }

    pub fn set_storage_budget(&mut self, budget: StorageBudget) {
        self.storage_budget = Some(budget);
    }

    pub fn set_sample_group_rss(&mut self, value: bool) {
        self.sample_group_rss = value;
    }

    pub fn set_codegen_config(&mut self, config: CodegenConfig) {
        self.codegen = config;
        self.gcc_selection = None;
    }

    pub fn set_frontend_jobs(&mut self, jobs: Option<u32>) {
        self.frontend_jobs = jobs;
    }

    pub fn set_incremental(&mut self, incremental: bool) {
        self.incremental = incremental;
    }

    pub fn set_timings(&mut self, timings: bool) {
        self.timings = timings;
    }

    pub fn cleanup_targets(&mut self) -> Result<Vec<PathBuf>> {
        let removed =
            cleanup_run_targets(self.root.parent().context("Workspace root has no parent")?)?;
        self.prepared_projects.clear();
        Ok(removed)
    }

    pub fn cleanup_project_target(
        &mut self,
        backend: RustBackend,
        opt_level: u8,
    ) -> Result<Vec<PathBuf>> {
        let workspace = self
            .root
            .join(format!("project-{}-o{opt_level}", backend.name()));
        let target = workspace.join("target");
        let root = self.root.parent().context("Workspace root has no parent")?;
        let removed = cleanup_owned_target(root, &target)?;
        self.prepared_projects.remove(&workspace);
        Ok(if removed { vec![target] } else { Vec::new() })
    }

    fn command(&self, command: &mut Command, timeout: Duration) -> Result<ProcessOutput> {
        match (&self.storage_budget, self.sample_group_rss) {
            (Some(budget), true) => run_command_sampled_group_with_budget(command, timeout, budget),
            (Some(budget), false) => run_command_with_budget(command, timeout, budget),
            (None, true) => run_command_sampled_group(command, timeout),
            (None, false) => run_command(command, timeout),
        }
    }

    pub fn run(&mut self, case: &Case, backend: RustBackend, opt_level: u8) -> Result<RustRun> {
        case.validate()?;
        ensure!(
            matches!(opt_level, 0 | 2),
            "Rust optimization level must be 0 or 2"
        );
        ensure!(
            !matches!(backend, RustBackend::RaJit | RustBackend::Rustd) || opt_level == 0,
            "daemon candidates need optimization level 0"
        );
        let workspace = self.root.join(format!("{}-o{opt_level}", backend.name()));
        fs::create_dir_all(workspace.join("src"))?;
        let manifest = format!(
            "[package]\nname = \"compiler-lab-case\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n\n[profile.dev]\nopt-level = {opt_level}\ndebug = 0\nincremental = false\ncodegen-units = 1\noverflow-checks = false\n"
        );
        write_if_changed(&workspace.join("Cargo.toml"), manifest.as_bytes())?;
        let toolchain = format!(
            "[toolchain]\nchannel = {}\n",
            serde_json::to_string(&self.toolchain)?
        );
        write_if_changed(&workspace.join("rust-toolchain.toml"), toolchain.as_bytes())?;
        let source = case.to_rust();
        fs::write(workspace.join("src/main.rs"), &source)?;
        let archive = self.next_archive(&workspace)?;
        fs::write(archive.join("main.rs"), source)?;
        save_json(&archive.join("case.json"), case)?;
        self.build_and_execute(
            BuildRequest {
                workspace: &workspace,
                manifest: &workspace.join("Cargo.toml"),
                binary: "compiler-lab-case",
                backend,
                opt_level,
                arguments: &[],
                locked: false,
                execute: true,
            },
            &archive,
        )
    }

    pub fn run_project(
        &mut self,
        manifest: &Path,
        binary: &str,
        backend: RustBackend,
        opt_level: u8,
        arguments: &[String],
    ) -> Result<RustRun> {
        ensure!(
            matches!(opt_level, 0 | 2),
            "Rust optimization level must be 0 or 2"
        );
        ensure!(
            !matches!(backend, RustBackend::RaJit | RustBackend::Rustd) || opt_level == 0,
            "daemon candidates need optimization level 0"
        );
        ensure!(
            !binary.is_empty() && !binary.contains(['/', '\\']),
            "invalid Cargo binary name"
        );
        let manifest = manifest
            .canonicalize()
            .context("Find the project manifest")?;
        let source_root = manifest.parent().context("Cargo manifest has no parent")?;
        ensure!(
            source_root.join("Cargo.lock").is_file(),
            "Project builds need Cargo.lock"
        );
        let workspace = self
            .root
            .join(format!("project-{}-o{opt_level}", backend.name()));
        fs::create_dir_all(&workspace)?;
        let request = BuildRequest {
            workspace: &workspace,
            manifest: &manifest,
            binary,
            backend,
            opt_level,
            arguments,
            locked: true,
            execute: true,
        };
        let mut preparation = None;
        if backend == RustBackend::RaJit && !self.prepared_projects.contains(&workspace) {
            let start = Instant::now();
            let archive = self.next_archive(&workspace)?;
            let bootstrap = self.build_and_execute(
                BuildRequest {
                    execute: false,
                    ..request
                },
                &archive,
            )?;
            if bootstrap.build.status != ProcessStatus::Success {
                return Ok(bootstrap);
            }
            let ready = bootstrap.backend_verified
                || self.wait_for_project(&manifest, &workspace, backend, opt_level, &archive)?;
            save_json(&archive.join("workspace-ready.json"), &ready)?;
            self.prepared_projects.insert(workspace.clone());
            preparation = Some(RustPreparation {
                archive,
                build: bootstrap.build,
                ready,
                elapsed_ns: start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64,
            });
        }
        let archive = self.next_archive(&workspace)?;
        let mut run = self.build_and_execute(request, &archive)?;
        if let Some(preparation) = preparation {
            run.evidence.push_str(&format!(
                "Preparation archive: {}\nWorkspace ready before comparison: {}\n",
                preparation.archive.display(),
                preparation.ready,
            ));
            run.preparation = Some(preparation);
            save_json(&archive.join("run.json"), &run)?;
        }
        Ok(run)
    }

    fn next_archive(&mut self, workspace: &Path) -> Result<PathBuf> {
        fs::create_dir_all(workspace.join("runs"))?;
        loop {
            let candidate = workspace
                .join("runs")
                .join(format!("{:016}", self.sequence));
            self.sequence = self
                .sequence
                .checked_add(1)
                .context("Rust run counter overflow")?;
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(candidate),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn wait_for_project(
        &self,
        manifest: &Path,
        workspace: &Path,
        backend: RustBackend,
        opt_level: u8,
        archive: &Path,
    ) -> Result<bool> {
        let source_root = manifest.parent().context("Cargo manifest has no parent")?;
        let start = Instant::now();
        let mut index = 0_u64;
        while start.elapsed() < self.timeout {
            let remaining = self.timeout.saturating_sub(start.elapsed());
            let mut command = self.cargo_command(source_root, backend, opt_level);
            command
                .arg("status")
                .env("CARGO_TARGET_DIR", workspace.join("target"));
            let output = self.command(&mut command, remaining)?;
            save_json(&archive.join(format!("readiness-{index:06}.json")), &output)?;
            if output.status == ProcessStatus::StorageLimit {
                return Err(CompilerStorageStop {
                    evidence: archive.to_owned(),
                    detail: output.stderr,
                }
                .into());
            }
            index += 1;
            if workspace_ready(&output, source_root) {
                return Ok(true);
            }
            if output.status != ProcessStatus::Success {
                return Ok(false);
            }
            std::thread::sleep(
                Duration::from_millis(200).min(self.timeout.saturating_sub(start.elapsed())),
            );
        }
        Ok(false)
    }

    fn build_and_execute(&mut self, request: BuildRequest<'_>, archive: &Path) -> Result<RustRun> {
        let BuildRequest {
            workspace,
            manifest,
            binary,
            backend,
            opt_level,
            arguments,
            locked,
            execute,
        } = request;
        let source_root = manifest.parent().context("Cargo manifest has no parent")?;
        if let Err(error) = self.check_backend_tools(backend) {
            fs::write(archive.join("error.txt"), format!("{error:#}"))?;
            return Err(error)
                .with_context(|| format!("The Rust workspace at {} stopped", workspace.display()));
        }
        if let Err(error) = self.prepare_codegen(backend, archive) {
            fs::write(archive.join("error.txt"), format!("{error:#}"))?;
            return Err(error)
                .with_context(|| format!("The Rust workspace at {} stopped", workspace.display()));
        }
        let selection = match backend {
            RustBackend::CgClif => self.clif_selection.as_ref(),
            RustBackend::CgGcc => self.gcc_selection.as_ref(),
            _ => None,
        };
        let codegen_flags = selection
            .map(|selection| selection.flags(opt_level))
            .transpose()?
            .unwrap_or_default();
        let target = workspace.join("target");
        let executable = target
            .join(&self.host)
            .join("debug")
            .join(format!("{binary}{}", std::env::consts::EXE_SUFFIX));
        let mut build_command = self.cargo_command(source_root, backend, opt_level);
        build_command.env("CARGO_TARGET_DIR", &target);
        build_command
            .arg("build")
            .args(["--profile", "dev", "--target", &self.host])
            .arg("--target-dir")
            .arg(&target)
            .arg("--manifest-path")
            .arg(manifest)
            .args(["--bin", binary, "--color", "never"])
            .args([
                "--config",
                "build.rustc-wrapper=\"\"",
                "--config",
                "build.rustc-workspace-wrapper=\"\"",
            ]);
        if locked {
            build_command.args(["--locked", "--offline"]);
        }
        if self.frontend_jobs.is_some() || selection.is_some() {
            build_command.arg("-vv");
        }
        if self.timings {
            build_command.arg("--timings");
        }
        if let Some(selection) = selection {
            selection.configure(&mut build_command, &codegen_flags);
            save_json(&archive.join("codegen-selection.json"), selection)?;
            save_json(&archive.join("rustflags.json"), &codegen_flags)?;
            let environment: Vec<_> = build_command
                .get_envs()
                .map(|(key, value)| (key.to_string_lossy(), value.map(OsStr::to_string_lossy)))
                .collect();
            save_json(&archive.join("build-environment.json"), &environment)?;
            for name in [
                "rustc-selection.json",
                "rustc-selection-command.txt",
                "rustc-version.json",
            ] {
                fs::copy(self.root.join(name), archive.join(name))?;
            }
        }
        let build_description = describe(&build_command);
        fs::write(archive.join("build-command.txt"), &build_description)?;
        let build = match self.command(&mut build_command, self.timeout) {
            Ok(output) => output,
            Err(error) => {
                fs::write(archive.join("error.txt"), format!("{error:#}"))?;
                let _ = preserve_executable(&executable, archive)?;
                return Err(error);
            }
        };
        save_json(&archive.join("build.json"), &build)?;
        let mut evidence = format!(
            "Workspace: {}\nManifest: {}\nBinary: {}\nArchive: {}\nToolchain: {}\nRustc: {}\nHost target: {}\nProfile: dev\nOptimization: {}\nBuild command: {}\n",
            workspace.display(),
            manifest.display(),
            binary,
            archive.display(),
            self.toolchain,
            self.rustc.display(),
            self.host,
            opt_level,
            build_description,
        );
        let backend_verified = build.status == ProcessStatus::Success
            && (matches!(
                backend,
                RustBackend::Rustc | RustBackend::CgClif | RustBackend::CgGcc
            ) || daemon_build_evidence(&build, backend));
        if backend == RustBackend::Rustc {
            evidence.push_str(
                "Compiler selection: direct toolchain rustc, without compiler wrappers.\n",
            );
        } else if let Some(selection) = selection {
            evidence.push_str(&format!(
                "Compiler selection: exact backend library through -Zcodegen-backend. No fallback is permitted.\nBackend: {}\nBackend BLAKE3: {}\nRustc BLAKE3: {}\nSysroot: {}\nSelection evidence: {}\nRust flags: {:?}\n",
                selection.backend.path.display(),
                selection.backend.blake3,
                selection.rustc.blake3,
                selection.sysroot.display(),
                archive.join("codegen-selection.json").display(),
                codegen_flags,
            ));
            if let Some(library) = &selection.library {
                evidence.push_str(&format!(
                    "CG_GCCJIT_LIBRARY_PATH: {}\nLibrary BLAKE3: {}\nLibrary search directory: {}\n",
                    library.path.display(),
                    library.blake3,
                    selection.library_directory.as_ref().context("GCC library has no directory")?.display(),
                ));
            }
        } else if build.status != ProcessStatus::StorageLimit {
            evidence.push_str(if backend_verified {
                "Compiler selection: daemon-specific Finished profile marker proves this build.\n"
            } else {
                "Compiler selection: unverified. No daemon-specific build evidence proves this invocation.\n"
            });
            let documentation = match backend {
                RustBackend::RaJit => {
                    "https://github.com/indexable-inc/ra-jit/blob/main/docs/cargo.md"
                }
                RustBackend::Rustd => "https://github.com/DioxusLabs/rustd/blob/main/docs/cargo.md",
                RustBackend::Rustc | RustBackend::CgClif | RustBackend::CgGcc => unreachable!(),
            };
            evidence.push_str(&format!("Adapter documentation: {documentation}\n"));
            let mut status = self.cargo_command(source_root, backend, opt_level);
            status.arg("status").env("CARGO_TARGET_DIR", &target);
            evidence.push_str(&format!("Status command: {}\n", describe(&status)));
            match self.command(&mut status, self.timeout) {
                Ok(output) => {
                    save_json(&archive.join("daemon-status.json"), &output)?;
                    if output.status == ProcessStatus::StorageLimit {
                        let _ = preserve_executable(&executable, archive)?;
                        return Err(CompilerStorageStop {
                            evidence: archive.to_owned(),
                            detail: output.stderr,
                        }
                        .into());
                    }
                    evidence.push_str(&format!(
                        "Status result: {:?}\nStatus stdout:\n{}\nStatus stderr:\n{}\n",
                        output.status, output.stdout, output.stderr
                    ));
                    if let Some(path) = worker_log_path(&output, source_root) {
                        let destination = archive.join("worker.log");
                        match fs::copy(path, &destination) {
                            Ok(_) => evidence.push_str(&format!(
                                "Worker log archive: {}\n",
                                destination.display()
                            )),
                            Err(error) => evidence.push_str(&format!(
                                "Worker log copy failed for {}: {error}\n",
                                path.display()
                            )),
                        }
                    } else {
                        evidence.push_str("Status has no worker log for this project.\n");
                    }
                }
                Err(error) if self.storage_budget.is_some() => {
                    let _ = preserve_executable(&executable, archive)?;
                    fs::write(archive.join("error.txt"), format!("{error:#}"))?;
                    return Err(error);
                }
                Err(error) => evidence.push_str(&format!("Status error: {error:#}\n")),
            }
        }
        let execution = if build.status == ProcessStatus::Success && execute {
            let mut command = Command::new(&executable);
            clean_environment(&mut command, &self.run_path);
            command.current_dir(source_root).args(arguments);
            evidence.push_str(&format!("Execution command: {}\n", describe(&command)));
            let output = match self.command(&mut command, self.timeout) {
                Ok(output) => output,
                Err(error) if self.storage_budget.is_some() => {
                    let _ = preserve_executable(&executable, archive)?;
                    fs::write(archive.join("error.txt"), format!("{error:#}"))?;
                    return Err(error);
                }
                Err(error) => ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: crate::process::ProcessTermination::unknown(
                        crate::process::UnknownTermination::NotStarted,
                    ),
                    status: ProcessStatus::Failure,
                    exit_code: None,
                    stdout_utf8: None,
                    stderr_utf8: None,
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: String::new(),
                    stderr: format!("cannot execute built program: {error:#}"),
                    elapsed_ms: 0,
                },
            };
            save_json(&archive.join("execution.json"), &output)?;
            Some(output)
        } else {
            None
        };
        if execute && let Some(retained) = preserve_executable(&executable, archive)? {
            evidence.push_str(&format!("Retained executable: {}\n", retained.display()));
        }
        let run = RustRun {
            build,
            execution,
            backend_verified,
            evidence,
            preparation: None,
        };
        save_json(&archive.join("run.json"), &run)?;
        Ok(run)
    }

    fn cargo_command(&self, workspace: &Path, backend: RustBackend, opt_level: u8) -> Command {
        let mut command = Command::new(&self.cargo);
        clean_environment(&mut command, &self.run_path);
        command
            .current_dir(workspace)
            .arg(format!("+{}", self.toolchain));
        if self.timings {
            command.args(["-Z", "mem-stats"]);
        }
        let encoded = encoded_rustflags(opt_level, self.frontend_jobs, &self.linker);
        command
            .env("RUSTUP_TOOLCHAIN", &self.toolchain)
            .env("CARGO_HOME", self.root.join("cargo-home"))
            .env("RUSTC", &self.rustc)
            .env("CC", &self.cc)
            .env("RUSTC_WRAPPER", "")
            .env("RUSTC_WORKSPACE_WRAPPER", "")
            .env("CARGO_ENCODED_RUSTFLAGS", encoded)
            .env("CARGO_TARGET_DIR", workspace.join("target"))
            .env(
                "CARGO_INCREMENTAL",
                if self.incremental { "1" } else { "0" },
            )
            // The probe only executes the binary, so debug info would inflate the storage use.
            .env("CARGO_PROFILE_DEV_DEBUG", "0")
            .env("CARGO_TERM_COLOR", "never");
        if let Some(cxx) = &self.cxx {
            command.env("CXX", cxx);
        }
        if matches!(backend, RustBackend::RaJit | RustBackend::Rustd) {
            command.arg(backend.name());
            let prefix = if backend == RustBackend::RaJit {
                "RA_JIT"
            } else {
                "RUSTD"
            };
            command
                .env(format!("{prefix}_BACKEND"), "cranelift")
                .env(format!("{prefix}_OPT"), "0");
        }
        command
    }

    fn prepare_codegen(&mut self, backend: RustBackend, archive: &Path) -> Result<()> {
        let cached = match backend {
            RustBackend::CgClif => self.clif_selection.is_some(),
            RustBackend::CgGcc => self.gcc_selection.is_some(),
            _ => return Ok(()),
        };
        let evidence = self.root.join(format!("{}-sysroot.json", backend.name()));
        if !cached {
            let mut command = Command::new(&self.rustc);
            clean_environment(&mut command, &self.run_path);
            command.args(["--print", "sysroot"]);
            fs::write(archive.join("sysroot-command.txt"), describe(&command))?;
            let output = self.command(&mut command, self.timeout)?;
            save_json(&evidence, &output)?;
            save_json(&archive.join("sysroot.json"), &output)?;
            match output.status {
                ProcessStatus::Timeout => {
                    return Err(CompilerSetupTimeout {
                        stage: "codegen sysroot selection",
                        evidence,
                    }
                    .into());
                }
                ProcessStatus::StorageLimit => {
                    return Err(CompilerStorageStop {
                        evidence,
                        detail: output.stderr,
                    }
                    .into());
                }
                ProcessStatus::Success => {}
                ProcessStatus::Failure => {
                    return Err(UnavailableTool {
                        tool: backend.name().to_owned(),
                        detail: format!(
                            "Cannot query the selected rustc sysroot: {}",
                            output.stderr
                        ),
                    }
                    .into());
                }
            }
            let selection = match backend {
                RustBackend::CgClif => CodegenSelection::cranelift(
                    Path::new(output.stdout.trim()),
                    &self.rustc,
                    &self.host,
                )?,
                RustBackend::CgGcc => {
                    CodegenSelection::gcc(self.codegen.gcc.as_ref(), &self.rustc, &self.host)?
                }
                _ => unreachable!(),
            };
            match backend {
                RustBackend::CgClif => self.clif_selection = Some(selection),
                RustBackend::CgGcc => self.gcc_selection = Some(selection),
                _ => unreachable!(),
            }
        } else {
            fs::copy(evidence, archive.join("sysroot.json"))?;
        }
        Ok(())
    }

    fn check_backend_tools(&self, backend: RustBackend) -> Result<()> {
        let Some((plugin, names)) = backend.daemon_tools() else {
            return Ok(());
        };
        let plugin = executable(plugin, &self.path)?;
        let directory = plugin
            .parent()
            .context("Cargo plugin has no parent directory")?;
        for name in names {
            let path = directory.join(name);
            if !is_executable(&path) {
                return Err(UnavailableTool {
                    tool: (*name).to_owned(),
                    detail: format!(
                        "expected executable beside Cargo plugin: {}",
                        path.display()
                    ),
                }
                .into());
            }
        }
        Ok(())
    }
}

fn preserve_executable(executable: &Path, archive: &Path) -> Result<Option<PathBuf>> {
    match fs::symlink_metadata(executable) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "The compiled executable is not a regular file"
            );
            let retained = archive.join(executable.file_name().context("Executable has no name")?);
            fs::rename(executable, &retained).context("Preserve the compiled executable")?;
            Ok(Some(retained))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("Inspect the compiled executable"),
    }
}

fn cleanup_owned_target(root: &Path, target: &Path) -> Result<bool> {
    let relative = target
        .strip_prefix(root)
        .context("Cleanup path is outside the run")?;
    let mut parts = relative.components();
    let (Some(first), Some(workspace), Some(last), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        anyhow::bail!("Cleanup path is not an owned build target");
    };
    let components = [first, workspace, last];
    ensure!(
        components
            .iter()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
            && components[0].as_os_str() == "rust-workspaces"
            && components[2].as_os_str() == "target",
        "Cleanup path is not an owned build target"
    );
    let workspace = components[1].as_os_str();
    ensure!(
        [
            "rustc-o0",
            "rustc-o2",
            "ra-jit-o0",
            "rustd-o0",
            "cg-clif-o0",
            "cg-clif-o2",
            "cg-gcc-o0",
            "cg-gcc-o2",
            "project-rustc-o0",
            "project-rustc-o2",
            "project-ra-jit-o0",
            "project-rustd-o0",
            "project-cg-clif-o0",
            "project-cg-clif-o2",
            "project-cg-gcc-o0",
            "project-cg-gcc-o2",
        ]
        .iter()
        .any(|name| workspace == *name),
        "Cleanup workspace is not owned by this runner"
    );
    let mut path = root.to_owned();
    ensure!(
        !fs::symlink_metadata(root)?.file_type().is_symlink(),
        "The run root is a symbolic link"
    );
    for component in components {
        path.push(component.as_os_str());
        match fs::symlink_metadata(&path) {
            Ok(metadata) => ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "Cleanup cannot traverse a link or a file: {}",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error).context("Inspect the owned target path"),
        }
    }
    preserve_target_executables(target)?;
    crate::storage::remove_owned_tree(root, target)?;
    Ok(true)
}

fn preserve_target_executables(target: &Path) -> Result<()> {
    let workspace = target.parent().context("Target has no workspace")?;
    for host in fs::read_dir(target)? {
        let host = host?;
        if !host.file_type()?.is_dir() {
            continue;
        }
        let debug = host.path().join("debug");
        match fs::symlink_metadata(&debug) {
            Ok(metadata) => ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "The executable directory is not an owned directory"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("Inspect executable directory"),
        }
        for binary in ["compiler-lab", "compiler-lab-case"] {
            let executable = debug.join(format!("{binary}{}", std::env::consts::EXE_SUFFIX));
            match fs::symlink_metadata(&executable) {
                Ok(metadata) => ensure!(
                    metadata.is_file(),
                    "The executable is not a regular file: {}",
                    executable.display()
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).context("Inspect retained executable"),
            }
            let mut sequence = 0_u64;
            let archive = loop {
                let archive = workspace.join(format!("retained-executable-{sequence:016}"));
                match fs::create_dir(&archive) {
                    Ok(()) => break archive,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        sequence = sequence
                            .checked_add(1)
                            .context("Executable archive counter overflow")?;
                    }
                    Err(error) => return Err(error).context("Create executable archive"),
                }
            };
            let _ = preserve_executable(&executable, &archive)?;
        }
    }
    Ok(())
}

pub fn cleanup_run_targets(root: &Path) -> Result<Vec<PathBuf>> {
    match fs::symlink_metadata(root) {
        Ok(metadata) => ensure!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "The cleanup root is not an owned directory"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Inspect the cleanup root"),
    }
    let mut removed = Vec::new();
    for workspace in [
        "rustc-o0",
        "rustc-o2",
        "ra-jit-o0",
        "rustd-o0",
        "cg-clif-o0",
        "cg-clif-o2",
        "cg-gcc-o0",
        "cg-gcc-o2",
        "project-rustc-o0",
        "project-rustc-o2",
        "project-ra-jit-o0",
        "project-rustd-o0",
        "project-cg-clif-o0",
        "project-cg-clif-o2",
        "project-cg-gcc-o0",
        "project-cg-gcc-o2",
    ] {
        let target = root.join("rust-workspaces").join(workspace).join("target");
        if cleanup_owned_target(root, &target)? {
            removed.push(target);
        }
    }
    Ok(removed)
}

fn worker_log_path<'a>(output: &'a ProcessOutput, source: &Path) -> Option<&'a Path> {
    if output.status != ProcessStatus::Success {
        return None;
    }
    output
        .stdout
        .lines()
        .chain(output.stderr.lines())
        .find_map(|line| {
            let details = line.trim().strip_prefix("worker: pid ")?;
            let (_, project_log) = details.split_once(", ")?;
            let (project, log) = project_log.rsplit_once(", log ")?;
            (Path::new(project) == source).then(|| Path::new(log))
        })
}

fn workspace_ready(output: &ProcessOutput, source: &Path) -> bool {
    output.status == ProcessStatus::Success
        && output
            .stdout
            .lines()
            .chain(output.stderr.lines())
            .any(|line| {
                line.trim()
                    .strip_suffix(": ready")
                    .is_some_and(|path| Path::new(path) == source)
            })
}

// Upstream documents these markers as proof of the daemon build path.
// A generic Cargo Finished line and a ready daemon do not prove compiler selection.
fn daemon_build_evidence(build: &ProcessOutput, backend: RustBackend) -> bool {
    let marker = match backend {
        RustBackend::RaJit => "`dev` profile [ra-jit] target(s) in ",
        RustBackend::Rustd => "`dev` profile [rustd] target(s) in ",
        RustBackend::Rustc | RustBackend::CgClif | RustBackend::CgGcc => return false,
    };
    if build.stdout_utf8 != Some(true)
        || build.stderr_utf8 != Some(true)
        || build.stdout.len() > OUTPUT_LIMIT
        || build.stderr.len() > OUTPUT_LIMIT
    {
        return false;
    }
    let lines = || build.stdout.lines().chain(build.stderr.lines());
    if lines().any(|line| line.contains("building with cargo") || line.contains("rustc links `")) {
        return false;
    }
    lines().any(|line| {
        line.trim_start()
            .strip_prefix("Finished ")
            .is_some_and(|rest| rest.trim_start().starts_with(marker))
    })
}

/// Use the same search order as the Rust runner, including Cargo proxies.
pub fn driver_executable(name: &str) -> Result<PathBuf> {
    executable(name, &tool_path()?)
}

fn tool_path() -> Result<OsString> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(home).join(".cargo/bin"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(paths).context("cannot construct tool PATH")
}

fn c_compiler(variable: &str, fallback: &str, path: &OsStr) -> Result<PathBuf> {
    let named = std::env::var_os(variable).filter(|value| !value.is_empty());
    let candidate = named
        .as_deref()
        .map(Path::new)
        .unwrap_or_else(|| Path::new(fallback));
    if candidate.is_absolute() {
        ensure!(
            is_executable(candidate),
            "The {variable} tool is not executable: {}",
            candidate.display()
        );
        return Ok(candidate.to_path_buf());
    }
    if candidate.components().count() > 1 {
        let absolute = std::path::absolute(candidate)?;
        ensure!(
            is_executable(&absolute),
            "The {variable} tool is not executable: {}",
            absolute.display()
        );
        return Ok(absolute);
    }
    executable(
        candidate
            .to_str()
            .with_context(|| format!("The {variable} tool path is not UTF-8"))?,
        path,
    )
}

fn cxx_compiler(path: &OsStr) -> Result<Option<PathBuf>> {
    if std::env::var_os("CXX").is_none() {
        return Ok(None);
    }
    c_compiler("CXX", "c++", path).map(Some)
}

fn runner_tool_path(
    rustc: &Path,
    cc: &Path,
    linker: &Path,
    cxx: Option<&Path>,
) -> Result<OsString> {
    let mut directories: Vec<PathBuf> = vec![
        rustc
            .parent()
            .context("The pinned compiler has no parent directory")?
            .to_path_buf(),
        cc.parent()
            .context("The selected C compiler has no parent directory")?
            .to_path_buf(),
        linker
            .parent()
            .context("The selected linker has no parent directory")?
            .to_path_buf(),
    ];
    if let Some(cxx) = cxx
        && let Some(parent) = cxx.parent()
    {
        directories.push(parent.to_path_buf());
    }
    for directory in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        let directory = Path::new(directory);
        if directory.is_dir() {
            directories.push(directory.to_path_buf());
        }
    }
    directories.dedup();
    std::env::join_paths(directories).context("cannot construct pinned tool PATH")
}

fn executable(name: &str, path: &OsStr) -> Result<PathBuf> {
    for directory in std::env::split_paths(path) {
        let candidate = directory.join(name);
        if is_executable(&candidate) {
            // Preserve the executable name. Rustup selects its proxy from argv[0].
            let directory = if directory.as_os_str().is_empty() {
                Path::new(".")
            } else {
                directory.as_path()
            };
            return directory
                .canonicalize()
                .map(|directory| directory.join(name))
                .with_context(|| format!("cannot resolve executable {name}"));
        }
    }
    Err(UnavailableTool {
        tool: name.to_owned(),
        detail: "no executable exists on the tool PATH".to_owned(),
    }
    .into())
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn clean_environment(command: &mut Command, path: &OsStr) {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if matches!(
            name.as_ref(),
            "RUSTC"
                | "RUSTDOC"
                | "RUSTFLAGS"
                | "RUSTDOCFLAGS"
                | "RUSTC_WRAPPER"
                | "RUSTC_WORKSPACE_WRAPPER"
                | "RUSTUP_TOOLCHAIN"
                | "CARGO_ENCODED_RUSTFLAGS"
                | "CARGO_ENCODED_RUSTDOCFLAGS"
                | "CARGO_TARGET_DIR"
                | "CARGO_INCREMENTAL"
                | "GCC_PATH"
                | "CG_RUSTFLAGS"
        ) || name.starts_with("CARGO_BUILD_")
            || name.starts_with("CARGO_PROFILE_")
            || name.starts_with("CARGO_TARGET_")
            || name.starts_with("CARGO_LLVM_COV")
            || name.starts_with("LLVM_PROFILE")
            || name.starts_with("LLVM_COV")
            || name.starts_with("GCOV_")
            || name.starts_with("RA_JIT_")
            || name.starts_with("RUSTD_")
            || name.starts_with("CG_GCCJIT_")
        {
            command.env_remove(key);
        }
    }
    command.env("PATH", path);
}

fn describe(command: &Command) -> String {
    let arguments: Vec<_> = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    format!(
        "program={:?}, args={arguments:?}, cwd={:?}",
        command.get_program(),
        command.get_current_dir()
    )
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    match fs::read(path) {
        Ok(previous) if previous == bytes => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
    fs::write(path, bytes).with_context(|| format!("cannot write {}", path.display()))
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("cannot preserve {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(stderr: &str) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: stderr.to_owned(),
            elapsed_ms: 1,
        }
    }

    #[test]
    fn frontend_jobs_forward_the_documented_flag() {
        assert_eq!(
            encoded_rustflags(2, None, Path::new("/usr/bin/cc")),
            "-Copt-level=2\u{1f}-Clinker=/usr/bin/cc"
        );
        assert_eq!(
            encoded_rustflags(2, Some(4), Path::new("/usr/bin/cc")),
            "-Copt-level=2\u{1f}-Clinker=/usr/bin/cc\u{1f}-Zunstable-options\u{1f}--jobs-frontend=4"
        );
    }

    #[test]
    fn cargo_fallback_and_daemon_status_do_not_prove_compiler_selection() {
        let output =
            build("ra-jit: daemon ready\nFinished `dev` profile [unoptimized] target(s) in 1s\n");
        assert!(!daemon_build_evidence(&output, RustBackend::RaJit));
        let output = build(
            "Finished `dev` profile [ra-jit] target(s) in 1s\nra-jit: refused; building with cargo\n",
        );
        assert!(!daemon_build_evidence(&output, RustBackend::RaJit));
    }

    #[test]
    fn daemon_marker_must_identify_the_selected_backend() {
        let output = build("    Finished `dev` profile [ra-jit] target(s) in 0.24s\n");
        assert!(daemon_build_evidence(&output, RustBackend::RaJit));
        assert!(!daemon_build_evidence(&output, RustBackend::Rustd));
        let output = build("    Finished `dev` profile [rustd] target(s) in 0.24s\n");
        assert!(daemon_build_evidence(&output, RustBackend::Rustd));
    }

    #[cfg(unix)]
    #[test]
    fn daemon_selection_needs_complete_utf8_build_output() -> Result<()> {
        let shell = crate::validation::find_tool("sh")?;
        let limit = crate::process::OUTPUT_LIMIT;
        for backend in [RustBackend::RaJit, RustBackend::Rustd] {
            let marker = format!(
                "Finished `dev` profile [{}] target(s) in 0.01s\n",
                backend.name()
            );
            for stdout in [false, true] {
                for (tail, verified) in [
                    (String::new(), true),
                    (format!("printf %{}s x", limit - marker.len()), true),
                    (
                        format!(
                            "printf %{}s x; printf '\\nbuilding with cargo\\n'",
                            limit + 1
                        ),
                        false,
                    ),
                    ("printf '\\377'".into(), false),
                    ("printf '\\357\\277\\275'".into(), true),
                ] {
                    let redirect = if stdout { "" } else { " >&2" };
                    let script = format!("{{ printf '{marker}'; {tail}\n}}{redirect}");
                    let mut command = Command::new(&shell);
                    command.args(["-c", &script]);
                    let observed = run_command(&mut command, Duration::from_secs(30))?;
                    let decoded: ProcessOutput =
                        serde_json::from_slice(&serde_json::to_vec(&observed)?)?;
                    assert_eq!(decoded.status, ProcessStatus::Success);
                    assert_eq!(
                        daemon_build_evidence(&decoded, backend),
                        verified,
                        "{backend:?}, stdout={stdout}, {tail}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn unknown_build_encoding_cannot_prove_daemon_selection() {
        for backend in [RustBackend::RaJit, RustBackend::Rustd] {
            let original = build(&format!(
                "Finished `dev` profile [{}] target(s) in 0.01s\n",
                backend.name()
            ));
            for stdout in [false, true] {
                let mut observed = original.clone();
                if stdout {
                    observed.stdout_utf8 = None;
                } else {
                    observed.stderr_utf8 = None;
                }
                assert!(!daemon_build_evidence(&observed, backend));
            }
        }
    }

    #[test]
    fn another_ready_workspace_cannot_authorize_a_project_build() {
        let mut output = build("");
        output.stdout = "/other/project: ready\n/requested/project: loading\n".to_owned();
        let project = Path::new("/requested/project");
        assert!(!workspace_ready(&output, project));
        output.stdout.push_str("/requested/project/: ready\n");
        assert!(workspace_ready(&output, project));
        output.status = ProcessStatus::Failure;
        assert!(!workspace_ready(&output, project));
    }

    #[test]
    fn worker_logs_must_belong_to_the_requested_project() {
        let mut output = build("");
        output.stdout = "  worker: pid 1, /other/project/, log /tmp/other.log\n  worker: pid 2, /requested/project/, log /tmp/requested.log\n".to_owned();
        assert_eq!(
            worker_log_path(&output, Path::new("/requested/project")),
            Some(Path::new("/tmp/requested.log"))
        );
        assert_eq!(worker_log_path(&output, Path::new("/absent")), None);
        output.status = ProcessStatus::Failure;
        assert_eq!(
            worker_log_path(&output, Path::new("/requested/project")),
            None
        );
    }

    #[test]
    fn codegen_cleanup_preserves_external_tools_and_run_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let external = root.join("gcc-sysroot/lib");
        fs::create_dir_all(&external).unwrap();
        fs::write(external.join("libgccjit.so"), b"external tool").unwrap();
        let mut targets = Vec::new();
        for prefix in ["", "project-"] {
            for backend in [RustBackend::CgClif, RustBackend::CgGcc] {
                for level in [0, 2] {
                    let workspace = root
                        .join("rust-workspaces")
                        .join(format!("{prefix}{}-o{level}", backend.name()));
                    let target = workspace.join("target");
                    fs::create_dir_all(&target).unwrap();
                    fs::create_dir_all(workspace.join("runs/0000")).unwrap();
                    fs::write(
                        workspace.join("runs/0000/codegen-selection.json"),
                        b"identity",
                    )
                    .unwrap();
                    targets.push(target);
                }
            }
        }
        let removed = cleanup_run_targets(root).unwrap();
        assert_eq!(removed.len(), targets.len());
        for target in targets {
            assert!(removed.contains(&target));
            assert!(!target.exists());
            assert_eq!(
                fs::read(
                    target
                        .parent()
                        .unwrap()
                        .join("runs/0000/codegen-selection.json")
                )
                .unwrap(),
                b"identity"
            );
        }
        assert_eq!(
            fs::read(external.join("libgccjit.so")).unwrap(),
            b"external tool"
        );
    }

    #[test]
    fn codegen_backend_names_preserve_saved_selection() {
        for (backend, name, saved) in [
            (RustBackend::CgClif, "cg-clif", "\"cg_clif\""),
            (RustBackend::CgGcc, "cg-gcc", "\"cg_gcc\""),
        ] {
            assert_eq!(backend.name(), name);
            assert_eq!(serde_json::to_string(&backend).unwrap(), saved);
            assert_eq!(serde_json::from_str::<RustBackend>(saved).unwrap(), backend);
        }
    }

    #[test]
    fn completed_target_cleanup_retains_source_logs_and_executables() {
        for compiled in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path();
            let workspace = root.join("rust-workspaces/project-rustc-o0");
            let target = workspace.join("target");
            let debug = target.join("host/debug");
            fs::create_dir_all(&debug).unwrap();
            fs::create_dir_all(workspace.join("runs/0000")).unwrap();
            fs::create_dir_all(root.join("probes/case-0000/panic")).unwrap();
            let evidence = [
                root.join("source.rs"),
                workspace.join("runs/0000/build.json"),
                workspace.join("runs/0000/build-command.txt"),
                workspace.join("runs/0000/error.txt"),
                root.join("probes/case-0000/case.json"),
                root.join("probes/case-0000/panic/stderr.txt"),
            ];
            for path in &evidence {
                fs::write(path, b"retained evidence").unwrap();
            }
            fs::write(debug.join("partial.o"), b"temporary build output").unwrap();
            let binary = format!("compiler-lab{}", std::env::consts::EXE_SUFFIX);
            if compiled {
                fs::write(debug.join(&binary), b"compiled executable").unwrap();
            }
            assert_eq!(cleanup_run_targets(root).unwrap(), vec![target.clone()]);
            assert!(!target.exists());
            for path in evidence {
                assert_eq!(fs::read(path).unwrap(), b"retained evidence");
            }
            if compiled {
                assert_eq!(
                    fs::read(
                        workspace
                            .join("retained-executable-0000000000000000")
                            .join(binary)
                    )
                    .unwrap(),
                    b"compiled executable"
                );
            }
            assert!(cleanup_run_targets(root).unwrap().is_empty());
        }
    }

    #[test]
    fn cleanup_rejects_paths_without_run_ownership() {
        let directory = tempfile::tempdir().unwrap();
        let run = directory.path().join("run");
        let other = directory
            .path()
            .join("other/rust-workspaces/rustc-o0/target");
        fs::create_dir_all(&run).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("evidence.txt"), b"other run").unwrap();
        assert!(cleanup_owned_target(&run, &other).is_err());
        assert!(cleanup_owned_target(&run, &run).is_err());
        assert!(cleanup_owned_target(&run, &run.join("rust-workspaces/unknown/target")).is_err());
        assert!(cleanup_owned_target(&run, &run.join("rust-workspaces/../target")).is_err());
        assert_eq!(fs::read(other.join("evidence.txt")).unwrap(), b"other run");
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_does_not_follow_target_or_workspace_links() {
        use std::os::unix::fs::symlink;
        for link_workspace in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join("run");
            let other = directory.path().join("other");
            let workspace = root.join("rust-workspaces/rustc-o0");
            fs::create_dir_all(other.join("target")).unwrap();
            fs::write(other.join("target/evidence.txt"), b"other run").unwrap();
            if link_workspace {
                fs::create_dir_all(workspace.parent().unwrap()).unwrap();
                symlink(&other, &workspace).unwrap();
            } else {
                fs::create_dir_all(&workspace).unwrap();
                symlink(other.join("target"), workspace.join("target")).unwrap();
            }
            assert!(cleanup_run_targets(&root).is_err());
            assert_eq!(
                fs::read(other.join("target/evidence.txt")).unwrap(),
                b"other run"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_unlinks_nested_links_without_other_tree_changes() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("run");
        let target = root.join("rust-workspaces/rustc-o0/target");
        let other = directory.path().join("other");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("evidence.txt"), b"other run").unwrap();
        symlink(&other, target.join("external")).unwrap();
        cleanup_run_targets(&root).unwrap();
        assert!(!target.exists());
        assert_eq!(fs::read(other.join("evidence.txt")).unwrap(), b"other run");
    }
}

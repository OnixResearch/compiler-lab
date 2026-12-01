use super::{
    CommonOptions, Compiler, CompilerOptions, Outcome, Session, find_tool, hash_file,
    process_passed,
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod cases;

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const FIXTURE: &str = include_str!("target_fixtures/bounded.rs");
const INPUTS: [(u64, u64); 5] = [
    (0, 0),
    (1, 2),
    (u64::MAX, 17),
    (1u64 << 63, u64::MAX),
    (0x0123456789abcdef, 0xfedcba9876543210),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    CompileOnly,
    Native,
    Wasmtime,
    Emulator,
    Ssh,
}

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    #[arg(long, default_value = WASM_TARGET)]
    pub target: String,
    #[arg(long, value_enum, default_value = "wasmtime")]
    pub mode: Mode,
    /// Use this target sysroot for both compilers.
    #[arg(long)]
    pub sysroot: Option<PathBuf>,
    /// Select an exact linker executable.
    #[arg(long)]
    pub linker: Option<PathBuf>,
    /// Select an external emulator executable.
    #[arg(long)]
    pub runner: Option<PathBuf>,
    /// Each value is one argument. Exactly one value must be {binary}.
    #[arg(long, allow_hyphen_values = true)]
    pub runner_arg: Vec<String>,
    /// Use a dedicated SSH endpoint. Shared endpoints are not permitted.
    #[arg(long)]
    pub endpoint: Option<String>,
    /// Confirm that the SSH endpoint is isolated from other work.
    #[arg(long)]
    pub isolated_endpoint: bool,
    #[arg(long, default_value = "ssh")]
    pub ssh: PathBuf,
    #[arg(long, default_value = "scp")]
    pub scp: PathBuf,
    /// Each value is one SSH argument. Do not supply a remote command.
    #[arg(long, allow_hyphen_values = true)]
    pub ssh_arg: Vec<String>,
    /// Each value is one SCP argument.
    #[arg(long, allow_hyphen_values = true)]
    pub scp_arg: Vec<String>,
    /// Use the exact rows from a saved scalar case JSON file.
    #[arg(long, requires = "target_manifest")]
    pub case: Option<PathBuf>,
    /// Use a frozen Linux guest manifest for the saved case.
    #[arg(long, requires = "case")]
    pub target_manifest: Option<PathBuf>,
    /// Use a little-endian witness decoder for the s390x negative control.
    #[arg(long, requires = "case")]
    pub endian_negative_control: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceMode {
    CompileOnly,
    NativeHost,
    WasmRuntime,
    Emulator,
    RemoteEndpoint,
}

impl Mode {
    fn evidence(self) -> EvidenceMode {
        match self {
            Self::CompileOnly => EvidenceMode::CompileOnly,
            Self::Native => EvidenceMode::NativeHost,
            Self::Wasmtime => EvidenceMode::WasmRuntime,
            Self::Emulator => EvidenceMode::Emulator,
            Self::Ssh => EvidenceMode::RemoteEndpoint,
        }
    }
}

#[derive(Debug, Serialize)]
struct FileIdentity {
    path: PathBuf,
    blake3: String,
}

impl FileIdentity {
    fn read(path: &Path) -> Result<Self> {
        let path =
            fs::canonicalize(path).with_context(|| format!("cannot resolve {}", path.display()))?;
        let blake3 = hash_file(&path)?;
        Ok(Self { path, blake3 })
    }
}

#[derive(Debug, Serialize)]
struct Observation {
    stage: String,
    outcome: Outcome,
    detail: String,
}

#[derive(Debug, Serialize)]
struct Artifact {
    role: String,
    optimization: u8,
    identity: FileIdentity,
    decoded_outputs: Option<Vec<u64>>,
    executed: bool,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    request: serde_json::Value,
    host: Option<String>,
    target: String,
    evidence_mode: EvidenceMode,
    native_hardware_proof: bool,
    sysroot: Option<PathBuf>,
    target_library_directory: Option<PathBuf>,
    target_libraries: Vec<FileIdentity>,
    linker: Option<FileIdentity>,
    runner: Option<FileIdentity>,
    runtime: Option<String>,
    endpoint: Option<String>,
    remote_directory: Option<String>,
    source: Option<FileIdentity>,
    artifacts: Vec<Artifact>,
    observations: Vec<Observation>,
    outcome: Outcome,
    /// The first cause, so a reader of the top level sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    passed: bool,
}

impl Report {
    fn observe(&mut self, stage: &str, outcome: Outcome, detail: impl Into<String>) {
        let detail = super::sentence(detail.into());
        if outcome != Outcome::Pass && self.detail.is_none() {
            self.detail = Some(detail.clone());
        }
        self.observations.push(Observation {
            stage: stage.to_owned(),
            outcome,
            detail,
        });
        if outcome != Outcome::Pass {
            self.outcome = outcome;
        }
    }
}

pub fn run(options: Options) -> Result<bool> {
    validate_options(&options)?;
    if options.case.is_some() || options.target_manifest.is_some() || options.endian_negative_control {
        return cases::run(&options);
    }
    let mut session = options.common.session()?;
    let mut report = Report {
        schema: 1,
        request: serde_json::json!({
            "target": options.target,
            "mode": options.mode,
            "backend": options.compiler.backend,
            "toolchain": options.common.toolchain,
            "source_origin": "builtin:src/validation/target_fixtures/bounded.rs",
            "reference_backend": "rustc",
            "reference_optimization": 0,
            "candidate_optimization": 2,
            "inputs": INPUTS,
            "gcc_backend": options.compiler.gcc_backend,
            "gcc_sysroot": options.compiler.gcc_sysroot,
            "gcc_library": options.compiler.gcc_library,
            "timeout_ms": options.common.timeout_ms,
            "max_storage_mib": options.common.max_storage_mib,
            "min_free_mib": options.common.min_free_mib,
            "sysroot": options.sysroot,
            "linker": options.linker,
            "runner": options.runner,
            "runner_args": options.runner_arg,
            "endpoint": options.endpoint,
            "isolated_endpoint": options.isolated_endpoint,
            "ssh": options.ssh,
            "scp": options.scp,
            "ssh_args": options.ssh_arg,
            "scp_args": options.scp_arg,
        }),
        host: None,
        target: options.target.clone(),
        evidence_mode: options.mode.evidence(),
        native_hardware_proof: false,
        sysroot: None,
        target_library_directory: None,
        target_libraries: Vec::new(),
        linker: None,
        runner: None,
        runtime: None,
        endpoint: options.endpoint.clone(),
        remote_directory: None,
        source: None,
        artifacts: Vec::new(),
        observations: Vec::new(),
        outcome: Outcome::Unverified,
        detail: None,
        passed: false,
    };
    match execute(&options, &mut session, &mut report) {
        Ok(()) => {
            report.passed = !report.observations.is_empty()
                && report
                    .observations
                    .iter()
                    .all(|item| item.outcome == Outcome::Pass);
            if report.passed {
                report.outcome = Outcome::Pass;
                report.detail = pass_detail(&report.observations);
            }
        }
        Err(error) => report.observe("harness", Outcome::from_error(&error), format!("{error:#}")),
    }
    session.finish(&report, report.passed)
}

/// A target pass names its stage count and the stages that passed.
fn pass_detail(observations: &[Observation]) -> Option<String> {
    if observations.is_empty() {
        return None;
    }
    let stages: Vec<&str> = observations
        .iter()
        .map(|item| item.stage.as_str())
        .collect();
    Some(super::sentence(format!(
        "Every one of the {} target stages passed: {}.",
        stages.len(),
        stages.join(", ")
    )))
}

fn validate_mode(mode: Mode, host: &str, target: &str) -> Result<()> {
    if mode == Mode::Native && host != target {
        bail!("native execution requires the host target {host}, not {target}");
    }
    if mode == Mode::Wasmtime && target != WASM_TARGET {
        bail!("the Wasmtime runner requires {WASM_TARGET}, not {target}");
    }
    if mode != Mode::CompileOnly && target.starts_with("wasm") && mode != Mode::Wasmtime {
        bail!("this Wasm fixture requires the Wasmtime runner");
    }
    Ok(())
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<()> {
    let compiler = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    report.host = Some(compiler.toolchain.host.clone());
    if let Err(error) = validate_mode(options.mode, &compiler.toolchain.host, &options.target) {
        report.observe("runner-target", Outcome::Unsupported, error.to_string());
        return Ok(());
    }
    if !prepare_runner(options, session, report)? {
        return Ok(());
    }
    let mut query = compiler.command(0)?;
    query.args(["--print", "sysroot"]);
    if let Some(sysroot) = &options.sysroot {
        apply_sysroot(&mut query, sysroot)?;
    }
    let Some(sysroot) = query_path(session, report, "target-sysroot", &mut query)? else {
        return Ok(());
    };
    report.sysroot = Some(sysroot.clone());
    let mut query = compiler.command(0)?;
    query.args(["--print", "target-libdir", "--target", &options.target]);
    apply_sysroot(&mut query, &sysroot)?;
    let Some(libdir) = query_path(session, report, "target-libdir", &mut query)? else {
        return Ok(());
    };
    report.target_library_directory = Some(libdir.clone());
    if !libdir.is_dir() {
        report.observe(
            "target-libraries",
            Outcome::Unavailable,
            format!(
                "The target library directory {} is absent",
                libdir.display()
            ),
        );
        return Ok(());
    }
    let mut libraries = fs::read_dir(&libdir)?.collect::<std::io::Result<Vec<_>>>()?;
    libraries.sort_by_key(|entry| entry.file_name());
    let mut core_present = false;
    for entry in libraries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("libcore-") && name.ends_with(".rlib") {
            core_present = true;
        }
        if entry.file_type()?.is_file() {
            report
                .target_libraries
                .push(FileIdentity::read(&entry.path())?);
        }
    }
    if !core_present {
        report.observe(
            "target-libraries",
            Outcome::Unavailable,
            "The target core library is absent",
        );
        return Ok(());
    }
    report.observe(
        "target-libraries",
        Outcome::Pass,
        "Target library identities are recorded",
    );
    session.check_storage()?;
    let linker = if let Some(path) = &options.linker {
        executable(path)?
    } else if options.target == WASM_TARGET {
        let name = if cfg!(windows) {
            "rust-lld.exe"
        } else {
            "rust-lld"
        };
        let path = compiler
            .toolchain
            .sysroot
            .join("lib/rustlib")
            .join(&compiler.toolchain.host)
            .join("bin")
            .join(name);
        if !path.is_file() {
            report.observe(
                "linker",
                Outcome::Unavailable,
                "The toolchain Rust linker is absent",
            );
            return Ok(());
        }
        path
    } else if options.target == compiler.toolchain.host {
        find_tool("cc")?
    } else {
        report.observe(
            "linker",
            Outcome::Unavailable,
            "A non-host target requires an explicit linker",
        );
        return Ok(());
    };
    report.linker = Some(FileIdentity::read(&linker)?);
    let source = session.root.join("bounded.rs");
    fs::write(&source, FIXTURE)?;
    report.source = Some(FileIdentity::read(&source)?);
    session.check_storage()?;
    let wasm = options.target.starts_with("wasm");
    let extension = if wasm { "wasm" } else { "bin" };
    for (role, optimization) in [("reference", 0), ("candidate", 2)] {
        let output = session.root.join(format!("{role}.{extension}"));
        let mut command = if role == "reference" {
            let mut command = compiler.toolchain.rustc_command();
            command.args(["-C", "opt-level=0"]);
            command
        } else {
            compiler.command(optimization)?
        };
        command
            .arg(&source)
            .args(["--edition=2021", "--crate-name", "target_validation"])
            .args(["--target", &options.target])
            .args(["-C", "panic=abort", "-C", "codegen-units=1"])
            .arg("-C")
            .arg(format!("linker={}", linker.display()))
            .arg("-o")
            .arg(&output);
        apply_sysroot(&mut command, &sysroot)?;
        if wasm {
            command.arg("--crate-type=cdylib");
        }
        let process = session.run(&format!("compile-{role}"), &mut command)?;
        if !process_passed(&process) {
            report.observe(
                &format!("compile-{role}"),
                Outcome::from_process(&process),
                "Target compilation did not succeed",
            );
            return Ok(());
        }
        report.artifacts.push(Artifact {
            role: role.to_owned(),
            optimization,
            identity: FileIdentity::read(&output)?,
            decoded_outputs: None,
            executed: false,
        });
        report.observe(
            &format!("compile-{role}"),
            Outcome::Pass,
            "The target artifact exists with a recorded identity",
        );
    }
    if options.mode == Mode::CompileOnly {
        report.observe(
            "execution",
            Outcome::Pass,
            "execution was not requested. Evidence is compile-only",
        );
        return Ok(());
    }
    let remote = if options.mode == Mode::Ssh {
        let nonce = format!(
            "{}:{}:{}",
            session.root.display(),
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let directory = format!(
            "/tmp/compiler-lab-target-{}",
            blake3::hash(nonce.as_bytes()).to_hex()
        );
        report.remote_directory = Some(directory.clone());
        let mut command = ssh_command(options)?;
        command.args(["mkdir", "-m", "700", &directory]);
        let process = session.run("remote-create", &mut command)?;
        if !process_passed(&process) {
            report.observe(
                "remote-create",
                Outcome::from_process(&process),
                "cannot create the isolated remote directory",
            );
            return Ok(());
        }
        Some(directory)
    } else {
        None
    };
    let execution = execute_artifacts(options, session, report, remote.as_deref());
    if let Some(directory) = remote {
        let mut command = ssh_command(options)?;
        command.args(["rm", "-rf", "--", &directory]);
        match session.run("remote-cleanup", &mut command) {
            Ok(process) if process_passed(&process) => {
                report.observe(
                    "remote-cleanup",
                    Outcome::Pass,
                    "the owned remote directory was removed",
                );
            }
            Ok(process) => report.observe(
                "remote-cleanup",
                Outcome::from_process(&process),
                "remote cleanup failed",
            ),
            Err(error) => report.observe(
                "remote-cleanup",
                Outcome::from_error(&error),
                format!("{error:#}"),
            ),
        }
    }
    execution
}

fn query_path(
    session: &mut Session,
    report: &mut Report,
    label: &str,
    command: &mut Command,
) -> Result<Option<PathBuf>> {
    let process = session.run(label, command)?;
    if !process_passed(&process) {
        report.observe(
            label,
            Outcome::from_process(&process),
            "the compiler identity query failed",
        );
        return Ok(None);
    }
    let value = process.stdout.trim();
    if value.is_empty() || value.contains('\n') {
        report.observe(
            label,
            Outcome::HarnessError,
            "the compiler path query returned an invalid path",
        );
        return Ok(None);
    }
    Ok(Some(PathBuf::from(value)))
}

fn apply_sysroot(command: &mut Command, sysroot: &Path) -> Result<()> {
    let mut arguments = command.get_args();
    while let Some(argument) = arguments.next() {
        if argument == "--sysroot" {
            let current = arguments
                .next()
                .context("the backend sysroot argument is absent")?;
            if fs::canonicalize(current)? != fs::canonicalize(sysroot)? {
                bail!("the explicit sysroot conflicts with the selected backend sysroot");
            }
            return Ok(());
        }
    }
    command.arg("--sysroot").arg(sysroot);
    Ok(())
}

fn executable(path: &Path) -> Result<PathBuf> {
    if path.components().count() == 1 {
        find_tool(path.to_str().context("the executable name is not UTF-8")?)
    } else {
        fs::canonicalize(path).with_context(|| format!("cannot resolve {}", path.display()))
    }
}

/// Reject options that the selected mode would otherwise ignore.
fn validate_options(options: &Options) -> Result<()> {
    if options.mode != Mode::Emulator {
        ensure!(
            options.runner.is_none() && options.runner_arg.is_empty(),
            "--runner and --runner-arg need --mode emulator"
        );
    }
    if options.mode == Mode::Emulator {
        ensure!(
            options
                .runner_arg
                .iter()
                .filter(|arg| arg.as_str() == "{binary}")
                .count()
                == 1,
            "Emulator mode needs one runner argument equal to {{binary}}"
        );
    }
    if options.mode == Mode::Ssh {
        ensure!(
            options.isolated_endpoint && options.endpoint.as_deref().is_some_and(valid_endpoint),
            "SSH mode needs --isolated-endpoint and a safe --endpoint host name"
        );
    }
    if options.mode != Mode::Ssh {
        ensure!(
            options.endpoint.is_none() && !options.isolated_endpoint,
            "--endpoint and --isolated-endpoint need --mode ssh"
        );
        ensure!(
            options.ssh == std::path::Path::new("ssh")
                && options.scp == std::path::Path::new("scp"),
            "--ssh and --scp need --mode ssh"
        );
        ensure!(
            options.ssh_arg.is_empty() && options.scp_arg.is_empty(),
            "--ssh-arg and --scp-arg need --mode ssh"
        );
    }
    Ok(())
}

fn valid_endpoint(endpoint: &str) -> bool {
    !endpoint.is_empty()
        && !endpoint.starts_with('-')
        && endpoint
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"@._-".contains(&byte))
}

fn prepare_runner(options: &Options, _session: &mut Session, report: &mut Report) -> Result<bool> {
    match options.mode {
        Mode::CompileOnly | Mode::Native => {}
        Mode::Wasmtime => {
            report.runner = Some(FileIdentity::read(&std::env::current_exe()?)?);
            report.runtime = Some(format!(
                "Wasmtime {} with Cranelift and fuel",
                crate::wasm::WASMTIME_VERSION
            ));
        }
        Mode::Emulator => {
            let Some(runner) = &options.runner else {
                report.observe(
                    "runner",
                    Outcome::Unavailable,
                    "an emulator executable is required",
                );
                return Ok(false);
            };
            if options
                .runner_arg
                .iter()
                .filter(|arg| arg.as_str() == "{binary}")
                .count()
                != 1
            {
                report.observe(
                    "runner",
                    Outcome::Unsupported,
                    "emulator arguments require one exact {binary} argument",
                );
                return Ok(false);
            }
            report.runner = Some(FileIdentity::read(&executable(runner)?)?);
        }
        Mode::Ssh => {
            // SSH and SCP retain their native argument vectors.
            for args in [&options.ssh_arg, &options.scp_arg] {
                if args.iter().any(|arg| arg.contains('\0')) {
                    bail!("SSH arguments contain a null byte");
                }
            }
            report.runner = Some(FileIdentity::read(&executable(&options.ssh)?)?);
            let transfer = FileIdentity::read(&executable(&options.scp)?)?;
            _session.write("scp-identity.json", &transfer)?;
        }
    }
    Ok(true)
}

fn ssh_command(options: &Options) -> Result<Command> {
    let mut command = Command::new(executable(&options.ssh)?);
    command
        .args(&options.ssh_arg)
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "--",
        ])
        .arg(
            options
                .endpoint
                .as_ref()
                .context("SSH endpoint is absent")?,
        );
    Ok(command)
}

fn execute_artifacts(
    options: &Options,
    session: &mut Session,
    report: &mut Report,
    remote: Option<&str>,
) -> Result<()> {
    for index in 0..report.artifacts.len() {
        let binary = report.artifacts[index].identity.path.clone();
        let role = report.artifacts[index].role.clone();
        let mut command = match options.mode {
            Mode::Wasmtime => {
                let mut command = Command::new(std::env::current_exe()?);
                command
                    .args(["__target-wasm-worker", "--module"])
                    .arg(&binary);
                command
            }
            Mode::Native => Command::new(&binary),
            Mode::Emulator => {
                let mut command = Command::new(
                    &report
                        .runner
                        .as_ref()
                        .context("runner identity is absent")?
                        .path,
                );
                for argument in &options.runner_arg {
                    if argument == "{binary}" {
                        command.arg(&binary);
                    } else {
                        command.arg(argument);
                    }
                }
                command
            }
            Mode::Ssh => {
                let directory = remote.context("remote directory is absent")?;
                let destination = format!("{directory}/{role}.bin");
                let endpoint = options
                    .endpoint
                    .as_ref()
                    .context("SSH endpoint is absent")?;
                let mut copy = Command::new(executable(&options.scp)?);
                copy.args(&options.scp_arg)
                    .args([
                        "-o",
                        "BatchMode=yes",
                        "-o",
                        "StrictHostKeyChecking=yes",
                        "--",
                    ])
                    .arg(&binary)
                    .arg(format!("{endpoint}:{destination}"));
                let process = session.run(&format!("transfer-{role}"), &mut copy)?;
                if !process_passed(&process) {
                    report.observe(
                        &format!("transfer-{role}"),
                        Outcome::from_process(&process),
                        "the target binary transfer failed",
                    );
                    return Ok(());
                }
                let mut chmod = ssh_command(options)?;
                chmod.args(["chmod", "700", &destination]);
                let process = session.run(&format!("remote-permissions-{role}"), &mut chmod)?;
                if !process_passed(&process) {
                    report.observe(
                        &format!("remote-permissions-{role}"),
                        Outcome::from_process(&process),
                        "cannot set remote executable permissions",
                    );
                    return Ok(());
                }
                let mut command = ssh_command(options)?;
                command.arg(destination);
                command
            }
            Mode::CompileOnly => bail!("compile-only mode cannot execute an artifact"),
        };
        let process = session.run(&format!("execute-{role}"), &mut command)?;
        if !process_passed(&process) {
            report.observe(
                &format!("execute-{role}"),
                Outcome::from_process(&process),
                "the target runner did not succeed",
            );
            return Ok(());
        }
        let values = if options.mode == Mode::Wasmtime {
            let worker: WorkerOutput =
                serde_json::from_str(&process.stdout).context("invalid Wasmtime worker output")?;
            if worker.module_blake3 != report.artifacts[index].identity.blake3 {
                report.observe(
                    &format!("execute-{role}"),
                    Outcome::Fail,
                    "the worker module identity differs from the compiled artifact",
                );
                return Ok(());
            }
            worker.outputs
        } else {
            serde_json::from_str::<Vec<u64>>(&process.stdout)
                .context("the runner must return a JSON array of u64 values")?
        };
        if values.len() != INPUTS.len() {
            report.observe(
                &format!("execute-{role}"),
                Outcome::Fail,
                "the runner output count differs from the fixture input count",
            );
            return Ok(());
        }
        report.artifacts[index].executed = true;
        report.artifacts[index].decoded_outputs = Some(values);
        report.observe(
            &format!("execute-{role}"),
            Outcome::Pass,
            "the runner returned decoded target outputs",
        );
    }
    let expected = report.artifacts[0]
        .decoded_outputs
        .as_ref()
        .context("reference outputs are absent")?;
    let actual = report.artifacts[1]
        .decoded_outputs
        .as_ref()
        .context("candidate outputs are absent")?;
    if expected != actual {
        report.observe(
            "same-target-comparison",
            Outcome::Fail,
            "candidate outputs differ from the same-target reference",
        );
        return Ok(());
    }
    // A matching host triple alone does not prove target execution.
    report.native_hardware_proof = proves_native_execution(
        options.mode,
        report.host.as_deref().unwrap_or(""),
        &options.target,
        true,
    );
    report.observe(
        "same-target-comparison",
        Outcome::Pass,
        "candidate outputs equal the same-target reference outputs",
    );
    Ok(())
}

fn proves_native_execution(mode: Mode, host: &str, target: &str, outputs_match: bool) -> bool {
    mode == Mode::Native && host == target && outputs_match
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkerOutput {
    module_blake3: String,
    outputs: Vec<u64>,
}

/// Execute the bounded fixture in a child process.
/// The caller must apply Session process and storage limits.
pub fn wasm_worker(module: &Path) -> Result<()> {
    let bytes = fs::read(module).context("cannot read the target Wasm module")?;
    let mut config = wasmtime::Config::new();
    config.strategy(wasmtime::Strategy::Cranelift);
    config.consume_fuel(true);
    let engine = wasmtime::Engine::new(&config).map_err(wasm_error)?;
    let module = wasmtime::Module::from_binary(&engine, &bytes).map_err(wasm_error)?;
    let mut store = wasmtime::Store::new(&engine, ());
    store.set_fuel(1_000_000).map_err(wasm_error)?;
    let instance = wasmtime::Instance::new(&mut store, &module, &[]).map_err(wasm_error)?;
    let function = instance
        .get_typed_func::<(i64, i64), i64>(&mut store, "target_probe")
        .map_err(wasm_error)?;
    let mut outputs = Vec::with_capacity(INPUTS.len());
    for (x, y) in INPUTS {
        outputs.push(
            function
                .call(&mut store, (x as i64, y as i64))
                .map_err(wasm_error)? as u64,
        );
    }
    let output = WorkerOutput {
        module_blake3: blake3::hash(&bytes).to_hex().to_string(),
        outputs,
    };
    println!("{}", serde_json::to_string(&output)?);
    Ok(())
}

fn wasm_error(error: wasmtime::Error) -> anyhow::Error {
    anyhow::Error::from_boxed(error.into_boxed_dyn_error())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target pass names its stages and keeps one final stop.
    #[test]
    fn a_target_pass_names_its_stages() {
        assert_eq!(pass_detail(&[]), None);
        let observations = vec![
            Observation {
                stage: "compile-reference".to_owned(),
                outcome: Outcome::Pass,
                detail: String::new(),
            },
            Observation {
                stage: "execute-candidate".to_owned(),
                outcome: Outcome::Pass,
                detail: String::new(),
            },
        ];
        let detail = pass_detail(&observations).expect("A pass names its stages");
        assert!(detail.contains("2 target stages"), "{detail}");
        assert!(
            detail.contains("compile-reference, execute-candidate"),
            "{detail}"
        );
        assert!(detail.ends_with('.'), "{detail}");
        assert!(!detail.ends_with(".."), "{detail}");
    }

    /// The first failing stage reaches the top level.
    #[test]
    fn the_first_failing_stage_reaches_the_top_level() {
        let mut report = Report {
            schema: 1,
            request: serde_json::json!({}),
            host: None,
            target: "wasm32-unknown-unknown".to_owned(),
            evidence_mode: EvidenceMode::WasmRuntime,
            native_hardware_proof: false,
            sysroot: None,
            target_library_directory: None,
            target_libraries: Vec::new(),
            linker: None,
            runner: None,
            runtime: None,
            endpoint: None,
            remote_directory: None,
            source: None,
            artifacts: Vec::new(),
            observations: Vec::new(),
            outcome: Outcome::Unverified,
            detail: None,
            passed: false,
        };
        report.observe("target-libraries", Outcome::Unavailable, "absent");
        report.observe("runner", Outcome::Unavailable, "also absent");
        assert_eq!(report.detail.as_deref(), Some("absent."));
        assert_eq!(report.observations[0].detail, "absent.");
        assert_eq!(report.observations[1].detail, "also absent.");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["detail"], "absent.");
        assert_eq!(value["observations"][0]["stage"], "target-libraries");
    }

    #[test]
    fn native_mode_rejects_a_non_host_target() {
        assert!(
            validate_mode(
                Mode::Native,
                "aarch64-apple-darwin",
                "x86_64-unknown-linux-gnu"
            )
            .is_err()
        );
        assert!(
            validate_mode(Mode::Native, "aarch64-apple-darwin", "aarch64-apple-darwin").is_ok()
        );
    }

    #[test]
    fn mode_specific_options_need_their_mode() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: Options,
        }
        let emulator_option =
            Cli::parse_from(["target", "--out", "evidence", "--runner-arg", "{binary}"]);
        assert!(validate_options(&emulator_option.options).is_err());
        let ssh_option = Cli::parse_from(["target", "--out", "evidence", "--endpoint", "host"]);
        assert!(validate_options(&ssh_option.options).is_err());
        let plain = Cli::parse_from(["target", "--out", "evidence"]);
        validate_options(&plain.options).expect("A plain run needs no mode option");
        let emulator = Cli::parse_from([
            "target",
            "--out",
            "evidence",
            "--mode",
            "emulator",
            "--runner",
            "bin/runner",
            "--runner-arg",
            "{binary}",
        ]);
        validate_options(&emulator.options).expect("Emulator options match their mode");
    }

    #[test]
    fn wasm_runner_rejects_a_native_binary() {
        assert!(
            validate_mode(
                Mode::Wasmtime,
                "aarch64-apple-darwin",
                "aarch64-apple-darwin"
            )
            .is_err()
        );
        assert!(validate_mode(Mode::Wasmtime, "aarch64-apple-darwin", WASM_TARGET).is_ok());
    }

    #[test]
    fn compile_only_does_not_require_a_runner_or_host_target() {
        assert!(validate_mode(Mode::CompileOnly, "aarch64-apple-darwin", WASM_TARGET).is_ok());
        assert_eq!(Mode::CompileOnly.evidence(), EvidenceMode::CompileOnly);
        assert_ne!(Mode::CompileOnly.evidence(), Mode::Native.evidence());
    }

    #[test]
    fn execution_proof_requires_native_mode_host_match_and_matching_outputs() {
        let host = "aarch64-apple-darwin";
        assert!(proves_native_execution(Mode::Native, host, host, true));
        assert!(!proves_native_execution(Mode::Native, host, host, false));
        assert!(!proves_native_execution(
            Mode::Native,
            host,
            WASM_TARGET,
            true
        ));
        for mode in [Mode::CompileOnly, Mode::Wasmtime, Mode::Emulator, Mode::Ssh] {
            assert!(!proves_native_execution(mode, host, host, true));
        }
    }

    #[test]
    fn ssh_endpoints_reject_remote_shell_syntax() {
        assert!(valid_endpoint("worker@isolated-target.example"));
        for value in [
            "",
            "-oProxyCommand=bad",
            "worker@host:22",
            "host;id",
            "host\ncommand",
            "$(id)",
        ] {
            assert!(!valid_endpoint(value));
        }
    }

    #[test]
    fn backend_sysroot_does_not_duplicate_the_compiler_option() {
        let directory = tempfile::tempdir().unwrap();
        let mut command = Command::new("rustc");
        command.arg("--sysroot").arg(directory.path());
        apply_sysroot(&mut command, directory.path()).unwrap();
        assert_eq!(
            command.get_args().filter(|arg| *arg == "--sysroot").count(),
            1
        );
        let other = tempfile::tempdir().unwrap();
        assert!(apply_sysroot(&mut command, other.path()).is_err());
    }
}

//! Isolate the checker and record its exact trusted artifacts.

use super::{Session, hash_file, process_passed, repair_support, tools};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
pub(super) struct Artifact {
    pub path: PathBuf,
    pub blake3: String,
}

#[derive(Debug, Serialize)]
pub(super) struct Evidence {
    pub schema: u32,
    pub scope: &'static str,
    pub environment: BTreeMap<String, String>,
    pub versions: BTreeMap<String, String>,
    pub artifacts: Vec<Artifact>,
    pub closure_blake3: String,
    pub support: repair_support::SupportEvidence,
    pub allowed_lean_axioms: [&'static str; 3],
}

pub(super) struct Checker {
    pub root: PathBuf,
    pub evidence: Evidence,
    sandbox: Sandbox,
    environment: BTreeMap<OsString, OsString>,
}

#[derive(Debug)]
pub(super) struct Sandbox {
    executable: PathBuf,
}

impl Sandbox {
    pub fn locate() -> Result<Self> {
        let (name, path) = if cfg!(target_os = "macos") {
            ("sandbox-exec", Some(Path::new("/usr/bin/sandbox-exec")))
        } else {
            ("bwrap", None)
        };
        Ok(Self {
            executable: tools::locate(path, name)
                .with_context(|| format!("The repair checker requires {name}"))?,
        })
    }

    pub fn wrap(
        &self,
        command: &Command,
        writable: &[PathBuf],
        network: bool,
        clean: bool,
    ) -> Result<Command> {
        let mut wrapped = Command::new(&self.executable);
        if cfg!(target_os = "macos") {
            let mut policy = String::from(
                "(version 1)(allow default)(deny file-write*)(allow file-write* (literal \"/dev/null\"))",
            );
            if !network {
                policy.push_str("(deny network*)");
            }
            for path in writable {
                fs::create_dir_all(path)?;
                let path = path.canonicalize()?;
                policy.push_str(&format!(
                    "(allow file-write* (subpath {}))",
                    serde_json::to_string(&path.to_string_lossy())?
                ));
            }
            wrapped.args([OsStr::new("-p"), OsStr::new(&policy)]);
        } else if cfg!(target_os = "linux") {
            wrapped.args([
                "--die-with-parent",
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
            ]);
            if !network {
                wrapped.arg("--unshare-net");
            }
            for path in writable {
                fs::create_dir_all(path)?;
                let path = path.canonicalize()?;
                wrapped.arg("--bind").arg(&path).arg(&path);
            }
            wrapped.arg("--");
        } else {
            bail!("Repair isolation requires macOS sandbox-exec or Linux bubblewrap");
        }
        // macOS removes DYLD variables before sandbox-exec starts. env restores them inside the sandbox.
        if cfg!(target_os = "macos")
            && command
                .get_envs()
                .any(|(name, value)| value.is_some() && name.to_string_lossy().starts_with("DYLD_"))
        {
            wrapped.arg("/usr/bin/env");
            for (name, value) in command.get_envs() {
                if name.to_string_lossy().starts_with("DYLD_")
                    && let Some(value) = value
                {
                    let mut assignment = name.to_os_string();
                    assignment.push("=");
                    assignment.push(value);
                    wrapped.arg(assignment);
                }
            }
        }
        wrapped.arg(command.get_program()).args(command.get_args());
        if let Some(directory) = command.get_current_dir() {
            wrapped.current_dir(directory);
        }
        if clean {
            wrapped.env_clear();
        }
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => {
                    wrapped.env(name, value);
                }
                None => {
                    wrapped.env_remove(name);
                }
            }
        }
        Ok(wrapped)
    }

    pub fn generator(
        &self,
        command: &Command,
        external_root: &Path,
        run_root: &Path,
        cache: &Path,
        artifacts: &[Artifact],
    ) -> Result<Command> {
        let run_root = run_root.canonicalize()?;
        let mut writable = [
            external_root.canonicalize()?.join("results"),
            cache.to_owned(),
            run_root.join("generator-tmp"),
        ];
        for path in &mut writable {
            fs::create_dir_all(&path)?;
            *path = path.canonicalize()?;
        }
        for path in &writable[..2] {
            ensure!(
                !run_root.starts_with(path) && !path.starts_with(&run_root),
                "A generator write directory overlaps the acceptance workspace"
            );
        }
        ensure!(
            !artifacts
                .iter()
                .any(|artifact| writable.iter().any(|path| artifact.path.starts_with(path))),
            "A generator write directory contains a trusted artifact"
        );
        let mut command = self.wrap(command, &writable, true, false)?;
        for name in ["TMPDIR", "TMP", "TEMP"] {
            command.env(name, &writable[2]);
        }
        command.env("PYTHONDONTWRITEBYTECODE", "1");
        Ok(command)
    }
}

impl Checker {
    pub fn prepare(
        session: &mut Session,
        upstream: &Path,
        sysroot: &Path,
        verifier_root: &Path,
        lynette: &Path,
    ) -> Result<Self> {
        let upstream = upstream.canonicalize()?;
        let root = session.root.join("checker");
        fs::create_dir_all(&root)?;
        for entry in [
            "lean",
            "scripts",
            "examples",
            "case-studies",
            "tests",
            "crates",
            "Cargo.toml",
            "Cargo.lock",
            "lakefile.lean",
            "lake-manifest.json",
            "lean-toolchain",
            "docs/vcgen.md",
            "docs/ir.md",
        ] {
            copy_tree(&upstream.join(entry), &root.join(entry))?;
        }
        for entry in ["vrml_check", "vrml_sync"] {
            copy_tree(
                &upstream.join("target/debug").join(entry),
                &root.join("target/debug").join(entry),
            )?;
        }
        copy_tree(
            &upstream.join("crates/vermilion_direct/target/release/vermilion_direct"),
            &root.join("crates/vermilion_direct/target/release/vermilion_direct"),
        )?;
        copy_tree(&upstream.join(".lake/build"), &root.join(".lake/build"))?;
        if upstream.join(".lake/config").exists() {
            copy_tree(&upstream.join(".lake/config"), &root.join(".lake/config"))?;
        }
        link_directory(
            &upstream.join(".lake/packages").canonicalize()?,
            &root.join(".lake/packages"),
        )?;
        prepare_verus_checkout(
            &upstream.join(".verus-checkout").canonicalize()?,
            &root.join(".verus-checkout"),
        )?;
        fs::create_dir_all(root.join(".vermilion"))?;
        for entry in fs::read_dir(upstream.join(".vermilion"))? {
            let entry = entry?;
            let name = entry.file_name();
            let text = name.to_string_lossy();
            if text == "setup-verus-ok" || text.starts_with("rust-sysroot-") {
                copy_tree(&entry.path(), &root.join(".vermilion").join(name))?;
            }
        }
        let support = repair_support::prepare(&root)?;
        let sandbox = Sandbox::locate()?;
        let home = session.root.join("checker-home");
        let tmp = session.root.join("checker-tmp");
        fs::create_dir_all(&home)?;
        fs::create_dir_all(&tmp)?;
        let mut environment = BTreeMap::new();
        for name in ["PATH", "RUSTUP_HOME", "CARGO_HOME", "ELAN_HOME"] {
            if let Some(value) = std::env::var_os(name) {
                environment.insert(name.into(), value);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            environment
                .entry("RUSTUP_HOME".into())
                .or_insert_with(|| PathBuf::from(&home).join(".rustup").into());
            environment
                .entry("CARGO_HOME".into())
                .or_insert_with(|| PathBuf::from(&home).join(".cargo").into());
            environment
                .entry("ELAN_HOME".into())
                .or_insert_with(|| PathBuf::from(home).join(".elan").into());
        }
        environment.insert("HOME".into(), home.clone().into());
        environment.insert("TMPDIR".into(), tmp.clone().into());
        environment.insert("CARGO_NET_OFFLINE".into(), "true".into());
        environment.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
        environment.insert("ELAN_NO_UPDATE_CHECK".into(), "1".into());
        environment.insert("RUSTUP_AUTO_INSTALL".into(), "0".into());
        environment.insert("DYLD_LIBRARY_PATH".into(), sysroot.join("lib").into());
        environment.insert("LD_LIBRARY_PATH".into(), sysroot.join("lib").into());
        environment.insert("VERUS_ROOT".into(), verifier_root.as_os_str().to_owned());
        let mut checker = Self {
            root,
            sandbox,
            environment,
            evidence: Evidence {
                schema: 1,
                scope: "Source contracts through the pinned Verus front end, SMT solver, Vermilion translation, and Lean kernel under a 64-bit integer model. This is not a native-binary proof.",
                environment: BTreeMap::new(),
                versions: BTreeMap::new(),
                artifacts: Vec::new(),
                closure_blake3: String::new(),
                support,
                allowed_lean_axioms: ["propext", "Classical.choice", "Quot.sound"],
            },
        };
        checker.prepare_source_patches(session)?;
        let mut adapter_build = checker.command(tools::locate(None, "bash")?);
        adapter_build.args([
            "-c",
            "repository=\"$PWD\"; source scripts/verus_env.sh && rustup run \"$verus_toolchain\" cargo build --release --locked --offline --manifest-path crates/vermilion_direct/Cargo.toml",
        ]);
        let mut adapter_build = checker.sandbox.wrap(
            &adapter_build,
            &[checker.root.clone(), home.clone(), tmp.clone()],
            false,
            true,
        )?;
        let output = session.run("repair-adapter-build", &mut adapter_build)?;
        ensure!(
            process_passed(&output),
            "The isolated Vermilion adapter build failed: {}{}",
            output.stdout,
            output.stderr
        );
        let mut build = checker.command(tools::locate(None, "lake")?);
        build.args(["build", "Vermilion.Obligations", "vrml_gen"]);
        let mut build =
            checker
                .sandbox
                .wrap(&build, &[checker.root.clone(), home, tmp], false, true)?;
        let output = session.run("repair-support-build", &mut build)?;
        ensure!(
            process_passed(&output),
            "The isolated Lean support build failed: {}",
            output.stderr
        );
        let mut smoke = checker.command(tools::locate(None, "lake")?);
        smoke.args(["env", "lean", ".vermilion/repair-support-smoke.lean"]);
        let mut smoke = checker.sandbox.wrap(
            &smoke,
            &[
                checker.root.clone(),
                session.root.join("checker-home"),
                session.root.join("checker-tmp"),
            ],
            false,
            true,
        )?;
        let output = session.run("repair-support-smoke", &mut smoke)?;
        ensure!(
            process_passed(&output),
            "The reusable Lean support proof failed: {}{}",
            output.stdout,
            output.stderr
        );
        let mut cache = checker.command(tools::locate(None, "lake")?);
        cache.args(["env", "printenv", "LEAN_PATH"]);
        let mut cache = checker.sandbox.wrap(
            &cache,
            &[
                checker.root.clone(),
                session.root.join("checker-home"),
                session.root.join("checker-tmp"),
            ],
            false,
            true,
        )?;
        let output = session.run("repair-lean-path", &mut cache)?;
        ensure!(
            process_passed(&output),
            "Lake did not report the isolated Lean path"
        );
        fs::write(
            checker.root.join(".vermilion/lean-path"),
            output.stdout.trim(),
        )?;
        fs::write(checker.root.join(".vermilion/lake-build-stamp"), "")?;
        let mut prefix = checker.command(tools::locate(None, "lean")?);
        prefix.arg("--print-prefix");
        let output = checker.run(
            session,
            "repair-lean-sysroot",
            &prefix,
            &checker.root.join(".vermilion"),
        )?;
        ensure!(
            process_passed(&output),
            "Lean did not report its kernel installation"
        );
        let lean_root = PathBuf::from(output.stdout.trim());
        for (name, program, args) in [
            ("lean", tools::locate(None, "lean")?, vec!["--version"]),
            ("rustc", sysroot.join("bin/rustc"), vec!["-Vv"]),
            (
                "verus",
                verifier_root.join("rust_verify"),
                vec!["--version"],
            ),
        ] {
            let mut command = checker.command(program);
            command.args(args);
            let output = checker.run(
                session,
                &format!("repair-version-{name}"),
                &command,
                &checker.root.join(".vermilion"),
            )?;
            ensure!(
                process_passed(&output),
                "The trusted {name} version probe failed"
            );
            checker
                .evidence
                .versions
                .insert(name.to_owned(), output.stdout.trim().to_owned());
        }
        checker.capture_identity(verifier_root, lynette, sysroot, &lean_root)?;
        session.write("checker.json", &checker.evidence)?;
        Ok(checker)
    }

    fn prepare_source_patches(&self, session: &mut Session) -> Result<()> {
        let patch = tools::locate(None, "patch")?;
        let writable = [self.root.clone(), session.root.join("checker-tmp")];
        for (label, relative) in [
            (
                "proof-strategy",
                &self.evidence.support.proof_strategy_patch.path,
            ),
            (
                "stable-resolution",
                &self.evidence.support.adapter_patch.path,
            ),
            (
                "native-effects",
                &self.evidence.support.native_effects_patch.path,
            ),
            (
                "integer-bounds",
                &self.evidence.support.integer_bounds_patch.path,
            ),
        ] {
            let source = self.root.join(relative);
            let command = |reverse: bool| -> Result<Command> {
                let mut command = self.command(&patch);
                command
                    .args(["--forward", "--batch", "-p1", "-F0", "-i"])
                    .arg(&source);
                if reverse {
                    command.args(["--dry-run", "--reverse"]);
                }
                self.sandbox.wrap(&command, &writable, false, true)
            };
            let output = session.run(&format!("repair-{label}-check"), &mut command(true)?)?;
            if !process_passed(&output) {
                let output = session.run(&format!("repair-{label}-apply"), &mut command(false)?)?;
                ensure!(
                    process_passed(&output),
                    "The Vermilion {label} patch failed: {}{}",
                    output.stdout,
                    output.stderr
                );
            }
        }
        Ok(())
    }

    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.root).envs(&self.environment);
        command
    }

    pub fn run(
        &self,
        session: &mut Session,
        label: &str,
        command: &Command,
        case: &Path,
    ) -> Result<super::ProcessOutput> {
        let writable = [
            case.to_owned(),
            self.root.join(".vermilion"),
            self.root.join(".lake/build/lib/lean/generated"),
            session.root.join("checker-home"),
            session.root.join("checker-tmp"),
        ];
        let mut command = self.sandbox.wrap(command, &writable, false, true)?;
        session.run(label, &mut command)
    }

    pub fn generator(&self, command: &Command, external_root: &Path) -> Result<Command> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .context("HOME is absent")?;
        self.sandbox.generator(
            command,
            external_root,
            self.root
                .parent()
                .context("The checker has no run directory")?,
            &home.join(".cache/uv"),
            &self.evidence.artifacts,
        )
    }

    pub fn verify_identity(&self) -> Result<()> {
        for artifact in &self.evidence.artifacts {
            ensure!(
                hash_file(&artifact.path)? == artifact.blake3,
                "A trusted checker artifact changed: {}",
                artifact.path.display()
            );
        }
        Ok(())
    }

    fn capture_identity(
        &mut self,
        verifier_root: &Path,
        lynette: &Path,
        sysroot: &Path,
        lean_root: &Path,
    ) -> Result<()> {
        let mut artifacts = BTreeMap::new();
        let mut visited = BTreeSet::new();
        for path in [
            self.root.join("lean"),
            self.root.join("scripts"),
            self.root.join("lakefile.lean"),
            self.root.join("lake-manifest.json"),
            self.root.join("lean-toolchain"),
            self.root.join(".lake/build/lib/lean/Vermilion"),
            self.root.join(".lake/build/bin/vrml_gen"),
            self.root.join(".lake/packages"),
            self.root.join("target/debug/vrml_check"),
            self.root.join("target/debug/vrml_sync"),
            self.root
                .join("crates/vermilion_direct/target/release/vermilion_direct"),
            self.root.join(".verus-checkout/source/vir"),
            verifier_root.to_owned(),
            lynette.to_owned(),
        ] {
            collect_artifacts(&path, &mut visited, &mut artifacts)?;
        }
        for name in [
            "lean", "lake", "rustup", "cargo", "bash", "python3", "find", "grep", "sed", "cat",
            "head", "tail", "mkdir", "touch", "basename", "dirname", "env", "patch",
        ] {
            collect_artifacts(&tools::locate(None, name)?, &mut visited, &mut artifacts)?;
        }
        for path in [
            sysroot.join("lib"),
            sysroot.join("bin/rustc"),
            lean_root.join("lib/lean"),
            lean_root.join("bin/lean"),
        ] {
            collect_artifacts(&path, &mut visited, &mut artifacts)?;
        }
        for path in [std::env::current_exe()?, self.sandbox.executable.clone()] {
            collect_artifacts(&path, &mut visited, &mut artifacts)?;
        }
        self.evidence.artifacts = artifacts
            .into_iter()
            .map(|(path, blake3)| Artifact { path, blake3 })
            .collect();
        self.evidence.environment = self
            .environment
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let mut identity = blake3::Hasher::new();
        serde_json::to_writer(
            &mut identity,
            &(
                self.evidence.scope,
                &self.evidence.environment,
                &self.evidence.versions,
                &self.evidence.artifacts,
                &self.evidence.support,
                &self.evidence.allowed_lean_axioms,
            ),
        )?;
        self.evidence.closure_blake3 = identity.finalize().to_hex().to_string();
        Ok(())
    }
}

fn prepare_verus_checkout(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_name() != "source" {
            link_directory(&entry.path(), &target)?;
            continue;
        }
        fs::create_dir_all(&target)?;
        for child in fs::read_dir(entry.path())? {
            let child = child?;
            let child_target = target.join(child.file_name());
            if child.file_name() == "vir" {
                copy_tree(&child.path(), &child_target)?;
            } else {
                link_directory(&child.path(), &child_target)?;
            }
        }
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::metadata(source)
        .with_context(|| format!("Read checker artifact {}", source.display()))?;
    if metadata.is_dir() {
        fs::create_dir_all(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(
                name.to_str(),
                Some("target" | ".git" | ".vermilion" | "__pycache__")
            ) {
                continue;
            }
            copy_tree(&entry.path(), &destination.join(name))?;
        }
    } else if metadata.is_file() {
        fs::create_dir_all(
            destination
                .parent()
                .context("The checker artifact has no parent")?,
        )?;
        fs::copy(source, destination)?;
        fs::File::options()
            .write(true)
            .open(destination)?
            .set_times(fs::FileTimes::new().set_modified(metadata.modified()?))?;
    } else {
        bail!("The checker artifact is not a regular file or directory");
    }
    Ok(())
}

#[cfg(unix)]
fn link_directory(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(
        destination
            .parent()
            .context("The checker link has no parent")?,
    )?;
    std::os::unix::fs::symlink(source, destination)?;
    Ok(())
}

#[cfg(not(unix))]
fn link_directory(_: &Path, _: &Path) -> Result<()> {
    bail!("The isolated checker requires Unix filesystem links")
}

fn collect_artifacts(
    path: &Path,
    visited: &mut BTreeSet<PathBuf>,
    output: &mut BTreeMap<PathBuf, String>,
) -> Result<()> {
    let path = path
        .canonicalize()
        .with_context(|| format!("Resolve trusted artifact {}", path.display()))?;
    if !visited.insert(path.clone()) {
        return Ok(());
    }
    if path.is_dir() {
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            if matches!(entry.file_name().to_str(), Some(".git" | "__pycache__")) {
                continue;
            }
            collect_artifacts(&entry.path(), visited, output)?;
        }
    } else if path.is_file() {
        output.insert(path.clone(), hash_file(&path)?);
    } else {
        bail!("A trusted artifact is not a regular file");
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn sandbox_protects_frozen_files_and_allows_case_outputs() {
        let directory = tempfile::tempdir().unwrap();
        let frozen = directory.path().join("original.rs");
        let case = directory.path().join("case");
        fs::write(&frozen, b"original").unwrap();
        fs::create_dir(&case).unwrap();
        let sandbox = Sandbox::locate().unwrap();
        let writer = |path: &Path| {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", "printf changed > \"$1\"", "writer"])
                .arg(path);
            sandbox
                .wrap(&command, std::slice::from_ref(&case), false, true)
                .unwrap()
                .output()
                .unwrap()
        };
        assert!(!writer(&frozen).status.success());
        assert_eq!(fs::read(&frozen).unwrap(), b"original");
        let output = case.join("result");
        assert!(writer(&output).status.success());
        assert_eq!(fs::read(&output).unwrap(), b"changed");
    }

    #[test]
    fn generator_protects_tools_and_allows_results_and_private_temporary_files() {
        let directory = tempfile::tempdir().unwrap();
        let external = directory.path().join("external");
        let run = directory.path().join("run");
        let cache = directory.path().join("cache");
        fs::create_dir_all(&external).unwrap();
        fs::create_dir_all(&run).unwrap();
        let tool = external.join("tool");
        fs::write(&tool, b"original").unwrap();
        let artifacts = [Artifact {
            path: tool.canonicalize().unwrap(),
            blake3: hash_file(&tool).unwrap(),
        }];
        let sandbox = Sandbox::locate().unwrap();
        let execute = |script: &str, path: &Path| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script, "generator"]).arg(path);
            sandbox
                .generator(&command, &external, &run, &cache, &artifacts)
                .unwrap()
                .output()
                .unwrap()
        };
        assert!(!execute("printf changed > \"$1\"", &tool).status.success());
        assert_eq!(fs::read(&tool).unwrap(), b"original");
        let result = external.join("results/result");
        assert!(
            execute(
                "printf result > \"$1\" && printf temporary > \"$TMPDIR/probe\"",
                &result
            )
            .status
            .success()
        );
        assert_eq!(fs::read(&result).unwrap(), b"result");
        assert_eq!(
            fs::read(run.join("generator-tmp/probe")).unwrap(),
            b"temporary"
        );
    }

    #[test]
    fn generator_rejects_trusted_artifacts_and_acceptance_workspaces_in_write_directories() {
        let directory = tempfile::tempdir().unwrap();
        let external = directory.path().join("external");
        let run = directory.path().join("run");
        let cache = directory.path().join("cache");
        fs::create_dir_all(external.join("results")).unwrap();
        fs::create_dir_all(&run).unwrap();
        let tool = external.join("results/tool");
        fs::write(&tool, b"trusted").unwrap();
        let artifacts = [Artifact {
            path: tool.canonicalize().unwrap(),
            blake3: hash_file(&tool).unwrap(),
        }];
        let sandbox = Sandbox::locate().unwrap();
        let command = Command::new("/bin/true");
        assert!(
            sandbox
                .generator(&command, &external, &run, &cache, &artifacts)
                .is_err()
        );
        let nested_run = external.join("results/run");
        fs::create_dir_all(&nested_run).unwrap();
        assert!(
            sandbox
                .generator(&command, &external, &nested_run, &cache, &[])
                .is_err()
        );
    }
}

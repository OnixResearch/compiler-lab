//! A pinned upstream kernel check for the small static RISC-V exit0 control.
//!
//! The lane uses oft, Rocq, and LPS. It does not define machine semantics.

use super::{CommonOptions, Outcome, Session, hash_file, process_passed, tools};
use crate::validation::sentence;
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const COMMIT: &str = "98e995d4daced70a0a4aa2c810854b88720735f1";
const MODEL: &str = "f1006fe8178338a499b5e5c41be83006c4edd058";
const IMAGE: &str = "ghcr.io/theorem-labs/oss-fuzz-theorems-checker@sha256:cc9ae43a9f4b0dd59d7c8d30727d36e039bfe72a2a9f9c4a99c68e413037e902";
const BINARY: &str = "6114056c715d99eed82baecc287611936b5836907afe8f7e79b9fb702e86d6a8";
const STATEMENT: &str = "OssFuzzTheorems.Tests.toy.exit0.Statements.plain_halts";
const STATEMENT_PATH: &str = "tests/toy/exit0/Statements.v";
const PINS: &str = include_str!("binary_proof/pins.json");
// The narrow build excludes package declarations for the production corpus.
const BUILD: &[u8] = include_bytes!("binary_proof/dune-project");

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Prepared upstream source directory. Use the supplied fetch.py to create it.
    #[arg(long, conflicts_with = "fetch")]
    pub proofs_root: Option<PathBuf>,
    /// Fetch the small pinned sources into the session. Do not fetch production proofs.
    #[arg(long)]
    pub fetch: bool,
    /// Container runtime. The checker image must exist in its local image store.
    #[arg(long, value_enum, default_value = "container")]
    pub runtime: Runtime,
    /// Runtime binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub runtime_bin: Option<PathBuf>,
    /// Host Python binary for the optional source fetch.
    #[arg(long)]
    pub python: Option<PathBuf>,
    /// Candidate ELF. It must match the pinned 132-byte exit0 binary.
    #[arg(long)]
    pub binary: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Container,
    Docker,
}

impl Runtime {
    fn name(self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::Docker => "docker",
        }
    }
}

#[derive(Deserialize)]
struct Pins {
    commit: String,
    files: BTreeMap<String, Pin>,
}

#[derive(Deserialize)]
struct Pin {
    sha256: String,
    bytes: u64,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    upstream_commit: &'static str,
    model_commit: &'static str,
    checker_image: &'static str,
    binary_sha256: &'static str,
    statement: &'static str,
    statement_sha256: String,
    source_manifest_sha256: String,
    build_config_sha256: String,
    runtime: Runtime,
    runtime_blake3: Option<String>,
    runtime_version: Option<String>,
    kernel: Option<serde_json::Value>,
    detail: String,
    scope: &'static str,
}

#[derive(Debug)]
struct Rejected(String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Rejected {}

pub fn run(options: Options) -> Result<bool> {
    validate_options(&options)?;
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "common": options.common,
            "proofs_root": options.proofs_root,
            "fetch": options.fetch,
            "runtime": options.runtime,
            "runtime_bin": options.runtime_bin,
            "python": options.python,
            "binary": options.binary,
        }),
    )?;
    let pins: Pins = serde_json::from_str(PINS)?;
    ensure!(pins.commit == COMMIT, "The source revision differs");
    let statement = pins
        .files
        .get(STATEMENT_PATH)
        .context("The statement pin is absent")?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::HarnessError,
        upstream_commit: COMMIT,
        model_commit: MODEL,
        checker_image: IMAGE,
        binary_sha256: BINARY,
        statement: STATEMENT,
        statement_sha256: statement.sha256.clone(),
        source_manifest_sha256: sha256(PINS.as_bytes()),
        build_config_sha256: sha256(BUILD),
        runtime: options.runtime,
        runtime_blake3: None,
        runtime_version: None,
        kernel: None,
        detail: String::new(),
        scope: "Termination in LPS for valid launches and inputs. The premises use a 16 GiB budget and forced-only environment failures. Every execution exits with status 0 or 2. This is not compiler correctness.",
    };
    match check(&options, &mut session, &pins, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = if error.downcast_ref::<Rejected>().is_some() {
                Outcome::Fail
            } else {
                Outcome::from_error(&error)
            };
            report.detail = sentence(format!("{error:#}"));
        }
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

/// Reject an absent source option before the run starts, so the exit code is a usage error.
fn validate_options(options: &Options) -> Result<()> {
    // Clap rejects both options together, so only the absent pair needs a check here.
    ensure!(
        options.fetch || options.proofs_root.is_some(),
        "Use --fetch or --proofs-root"
    );
    Ok(())
}

fn check(
    options: &Options,
    session: &mut Session,
    pins: &Pins,
    report: &mut Report,
) -> Result<Outcome> {
    write_bytes(session, "pins.json", PINS.as_bytes())?;
    write_bytes(session, "check.py", include_bytes!("binary_proof/check.py"))?;
    if let Some(binary) = &options.binary {
        let bytes = read_pinned(binary, 132, BINARY)?;
        write_bytes(session, "candidate.bin", &bytes)?;
    }
    if let Some(root) = &options.proofs_root {
        let root = root.canonicalize().with_context(|| {
            format!("The prepared proof source is absent at {}", root.display())
        })?;
        for (name, pin) in &pins.files {
            let path = root.join(name);
            let resolved = path
                .canonicalize()
                .with_context(|| format!("Resolve the source {name} at {}", path.display()))?;
            ensure!(
                resolved.starts_with(&root),
                "The source {name} at {} leaves its directory {}",
                resolved.display(),
                root.display()
            );
            let bytes = read_pinned(&resolved, pin.bytes, &pin.sha256)?;
            write_bytes(session, &format!("source/{name}"), &bytes)?;
        }
    } else {
        write_bytes(session, "fetch.py", include_bytes!("binary_proof/fetch.py"))?;
        let python = match tools::locate(options.python.as_deref(), "python3") {
            Ok(path) => path,
            Err(error) => {
                report.detail = sentence(format!("The source fetch needs Python 3: {error:#}"));
                return Ok(Outcome::Unavailable);
            }
        };
        let mut fetch = Command::new(python);
        fetch
            .arg("-I")
            .arg(session.root.join("fetch.py"))
            .arg("--out")
            .arg(session.root.join("source"));
        let output = session.run("fetch-pinned-sources", &mut fetch)?;
        if !process_passed(&output) {
            report.detail = "The pinned source fetch failed. Read the command evidence.".to_owned();
            return Ok(Outcome::from_process(&output));
        }
    }
    write_bytes(session, "source/dune-project", BUILD)?;
    verify_sources(&session.root.join("source"), pins)?;
    let runtime = match tools::locate(options.runtime_bin.as_deref(), options.runtime.name()) {
        Ok(path) => path,
        Err(error) => {
            report.detail = sentence(format!("The container runtime is absent: {error:#}"));
            return Ok(Outcome::Unavailable);
        }
    };
    report.runtime_blake3 = Some(hash_file(&runtime)?);
    report.runtime_version = Some(tools::version(session, options.runtime.name(), &runtime)?);
    let mut inspect = Command::new(&runtime);
    inspect.args(["image", "inspect", IMAGE]);
    let output = session.run("inspect-pinned-checker", &mut inspect)?;
    if !process_passed(&output) {
        report.detail = format!(
            "Install the pinned image with {} image pull --platform linux/amd64 {IMAGE}",
            options.runtime.name()
        );
        return Ok(if matches!(Outcome::from_process(&output), Outcome::Fail) {
            Outcome::Unavailable
        } else {
            Outcome::from_process(&output)
        });
    }
    let mut command = Command::new(runtime);
    command.args([
        "run",
        "--rm",
        "--platform",
        "linux/amd64",
        "--network",
        "none",
    ]);
    match options.runtime {
        Runtime::Container => {
            command.args(["--cpus", "2", "--memory", "4G"]);
            if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                command.arg("--rosetta");
            }
        }
        Runtime::Docker => {
            command.args(["--pull", "never", "--cpuset-cpus", "0-1", "--memory", "4g"]);
        }
    }
    #[cfg(unix)]
    {
        // The process uses the caller's IDs. This prevents root-owned evidence.
        command
            .arg("--user")
            .arg(format!("{}:{}", unsafe { libc::getuid() }, unsafe {
                libc::getgid()
            }));
    }
    command
        .args([
            "--env",
            "HOME=/tmp",
            "--env",
            "PYTHONDONTWRITEBYTECODE=1",
            "--workdir",
            "/work",
            "--volume",
        ])
        .arg(format!("{}:/work", session.root.display()))
        .arg(IMAGE)
        .args(["python3", "-I", "/work/check.py"]);
    let output = session.run("upstream-kernel-check", &mut command)?;
    if !process_passed(&output) {
        report.detail =
            "The upstream kernel check failed. Read the command evidence and controls.log."
                .to_owned();
        return Ok(Outcome::from_process(&output));
    }
    session.check_storage()?;
    verify_sources(&session.root.join("source"), pins)?;
    verify_pinned(&session.root.join("exit0.plain"), 132, BINARY)?;
    let kernel_path = session.root.join("kernel.json");
    let metadata = fs::metadata(&kernel_path)
        .with_context(|| format!("Read the kernel report at {}", kernel_path.display()))?;
    ensure!(
        metadata.len() <= 65536,
        "The kernel report at {} is too large",
        kernel_path.display()
    );
    let kernel: serde_json::Value = serde_json::from_slice(&fs::read(&kernel_path)?)
        .with_context(|| format!("Decode the kernel report at {}", kernel_path.display()))?;
    ensure!(
        kernel["schema"] == 1 && kernel["kernel_checked"] == true,
        "The kernel report at {} is incomplete",
        kernel_path.display()
    );
    for (field, expected) in [
        ("checker_image", IMAGE),
        ("model_commit", MODEL),
        ("upstream_commit", COMMIT),
        ("binary_sha256", BINARY),
        ("statement", STATEMENT),
        ("statement_sha256", report.statement_sha256.as_str()),
        ("build_config_sha256", report.build_config_sha256.as_str()),
    ] {
        ensure!(
            kernel[field].as_str() == Some(expected),
            "The kernel identity differs: {field}"
        );
    }
    require_controls(&kernel)?;
    report.kernel = Some(kernel);
    report.detail = "Rocq checked the upstream theorem. Upstream controls rejected changed statements and extra axioms.".to_owned();
    Ok(Outcome::Pass)
}

/// The kernel record must report that its upstream controls passed.
fn require_controls(kernel: &serde_json::Value) -> Result<()> {
    ensure!(
        kernel["upstream_controls_passed"] == true,
        "The upstream controls did not pass: {}",
        kernel
            .get("upstream_controls")
            .and_then(|value| value.as_str())
            .unwrap_or("the kernel record names no control")
    );
    Ok(())
}

fn verify_sources(root: &Path, pins: &Pins) -> Result<()> {
    for (name, pin) in &pins.files {
        verify_pinned(&root.join(name), pin.bytes, &pin.sha256)?;
    }
    verify_pinned(
        &root.join("dune-project"),
        BUILD.len() as u64,
        &sha256(BUILD),
    )?;
    Ok(())
}

fn read_pinned(path: &Path, bytes: u64, expected: &str) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The pinned file".to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The pinned file is unreadable at {}",
                path.display()
            ))
        }
    })?;
    if !metadata.is_file() || metadata.len() != bytes {
        return Err(Rejected(format!(
            "The pinned file size or type differs at {}",
            path.display()
        ))
        .into());
    }
    let content = fs::read(path)?;
    let actual = sha256(&content);
    if content.len() as u64 != bytes || actual != expected {
        return Err(Rejected(format!(
            "The SHA-256 differs for {}. Expected {expected}. Actual {actual}",
            path.display()
        ))
        .into());
    }
    Ok(content)
}
fn verify_pinned(path: &Path, bytes: u64, expected: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() != bytes {
        return Err(Rejected(format!(
            "The pinned file size or type differs: {}",
            path.display()
        ))
        .into());
    }
    let mut reader = fs::File::open(path)?.take(bytes.saturating_add(1));
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 16384];
    let mut count = 0_u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        count += read as u64;
        digest.update(&buffer[..read]);
    }
    let actual = format!("{:x}", digest.finalize());
    if count != bytes || actual != expected {
        return Err(Rejected(format!(
            "The SHA-256 differs for {}. Expected {expected}. Actual {actual}",
            path.display()
        ))
        .into());
    }
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_bytes(session: &Session, name: &str, content: &[u8]) -> Result<()> {
    let path = session.root.join(name);
    fs::create_dir_all(path.parent().context("The output parent is absent")?)?;
    session.budget.create_stdout(&path)?.write_all(content)?;
    session.check_storage()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The controls refusal names the recorded control text.
    #[test]
    fn a_controls_refusal_names_the_control_text() {
        let kernel = serde_json::json!({
            "upstream_controls_passed": false,
            "upstream_controls": "changed statement admitted",
        });
        let error = require_controls(&kernel).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The upstream controls did not pass: changed statement admitted"
        );
        let silent = serde_json::json!({"upstream_controls_passed": false});
        assert_eq!(
            require_controls(&silent).unwrap_err().to_string(),
            "The upstream controls did not pass: the kernel record names no control"
        );
        let passed = serde_json::json!({"upstream_controls_passed": true});
        assert!(require_controls(&passed).is_ok());
    }

    #[test]
    fn an_absent_source_option_is_a_usage_error() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: Options,
        }
        let absent = Cli::parse_from(["binary-proof", "--out", "evidence"]);
        let error = validate_options(&absent.options).expect_err("The absent pair fails");
        assert!(error.to_string().contains("Use --fetch or --proofs-root"));
        let fetched = Cli::parse_from(["binary-proof", "--out", "evidence", "--fetch"]);
        validate_options(&fetched.options).expect("One source option passes");
    }

    #[test]
    fn changed_content_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input");
        fs::write(&path, b"original").unwrap();
        let expected = sha256(b"original");
        assert_eq!(read_pinned(&path, 8, &expected).unwrap(), b"original");
        fs::write(&path, b"modified").unwrap();
        assert!(
            read_pinned(&path, 8, &expected)
                .unwrap_err()
                .downcast_ref::<Rejected>()
                .is_some()
        );
    }
}

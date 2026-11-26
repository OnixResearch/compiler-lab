//! The pinned Relax host: its identity, its commands, and the output of its test driver.
//!
//! Relax is a library. The `nix/relax.nix` package builds a small host around the library's command
//! driver and writes an identity manifest beside it. Every command here first checks that manifest
//! against the compiled-in pins, the executable bytes, the bundled standard library tree, and the
//! version that the executable reports.

use super::super::{Outcome, Session, find_tool};
use crate::process::ProcessOutput;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const PINS: &[u8] = include_bytes!("pins.json");
/// The manifest path inside the host package.
pub(crate) const MANIFEST: &str = "share/compiler-lab/relax.json";
/// The host executable inside the host package.
const EXECUTABLE: &str = "bin/compiler-lab-relax-host";
/// The environment variable that carries the driver's session token into a live program.
pub(crate) const SESSION_VARIABLE: &str = "COMPILER_LAB_RELAX_SESSION";
/// Relax sizes its compiler thread budget from this variable; the lab fixes it.
const CPU_CORES: &str = "4";
const MAX_MANIFEST: u64 = 1024 * 1024;
const MAX_TREE_FILES: usize = 8192;

/// A refused identity: the selected host is not the pinned one.
#[derive(Debug)]
pub(crate) struct IdentityMismatch(pub(crate) String);

impl std::fmt::Display for IdentityMismatch {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for IdentityMismatch {}

/// A host that runs on another platform than the one the package supports.
#[derive(Debug)]
pub(crate) struct UnsupportedHost(pub(crate) String);

impl std::fmt::Display for UnsupportedHost {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for UnsupportedHost {}

/// Map a host error to its outcome: a mismatch is unverified and a foreign platform unsupported.
pub(crate) fn error_outcome(error: &anyhow::Error) -> Outcome {
    if error.downcast_ref::<IdentityMismatch>().is_some() {
        Outcome::Unverified
    } else if error.downcast_ref::<UnsupportedHost>().is_some() {
        Outcome::Unsupported
    } else {
        Outcome::from_error(error)
    }
}

fn mismatch(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(IdentityMismatch(message.into()).into())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pins {
    pub(crate) schema: u32,
    pub(crate) source_repository: String,
    pub(crate) source_revision: String,
    pub(crate) source_hash: String,
    pub(crate) relax_provenance: String,
    pub(crate) bootstrap_channel: String,
    pub(crate) check_first_variable: String,
}

pub(crate) fn pins() -> Result<Pins> {
    let pins: Pins = serde_json::from_slice(PINS).context("Parse the Relax pins")?;
    anyhow::ensure!(pins.schema == 1, "The Relax pins use an unknown schema");
    Ok(pins)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestHost {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) source: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestStd {
    pub(crate) path: PathBuf,
    pub(crate) tree_sha256: String,
    pub(crate) files: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bootstrap {
    pub(crate) channel: String,
    pub(crate) rustc: String,
}

/// The identity manifest that `nix/relax-build.py` writes into the host package.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub(crate) schema: u32,
    pub(crate) source_repository: String,
    pub(crate) source_revision: String,
    pub(crate) source_hash: String,
    pub(crate) source_path: PathBuf,
    pub(crate) relax_provenance: String,
    pub(crate) host: ManifestHost,
    pub(crate) std: ManifestStd,
    pub(crate) bootstrap: Bootstrap,
    pub(crate) target: String,
    pub(crate) check_first_variable: String,
    pub(crate) licenses: Vec<String>,
}

/// The effective CPU of this machine; Relax always compiles for the CPU that runs it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Cpu {
    pub(crate) model: Option<String>,
    pub(crate) flags_sha256: Option<String>,
}

/// A verified host: the checked manifest and the observations that bind it to this run.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) executable: PathBuf,
    pub(crate) executable_sha256: String,
    pub(crate) manifest_path: PathBuf,
    pub(crate) manifest_sha256: String,
    pub(crate) manifest: Manifest,
    /// The output of `--version`. It names the host, but it never proves an execution.
    pub(crate) reported_version: String,
    pub(crate) std_tree_sha256: String,
    pub(crate) std_files: u64,
    pub(crate) cpu: Cpu,
}

/// The native target that the host package supports.
pub(crate) fn native_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        _ => None,
    }
}

/// Resolve and verify the host. A missing executable reports unavailable.
pub(crate) fn resolve(session: &mut Session, host: &Path) -> Result<Identity> {
    let Some(target) = native_target() else {
        return Err(UnsupportedHost(format!(
            "The pinned Relax host is set up for native x86_64 Linux, not {} {}.",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
        .into());
    };
    let executable = find_tool(host.to_str().context("The Relax host path is not UTF-8")?)?
        .canonicalize()
        .context("Resolve the Relax host")?;
    let root = executable
        .parent()
        .and_then(Path::parent)
        .context("The Relax host has no package directory")?;
    let manifest_path = root.join(MANIFEST);
    let bytes = read_bounded(&manifest_path, MAX_MANIFEST).with_context(|| {
        format!(
            "Read the Relax identity manifest at {}",
            manifest_path.display()
        )
    })?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).context("Parse the Relax identity manifest")?;
    let pins = pins()?;
    check_manifest(&manifest, &pins, target)?;
    mismatch(
        root.join(&manifest.host.path)
            .canonicalize()
            .ok()
            .as_deref()
            == Some(executable.as_path()),
        "The identity manifest names another host executable.",
    )?;
    let executable_sha256 = file_sha256(&executable)?;
    mismatch(
        executable_sha256 == manifest.host.sha256,
        "The host executable differs from its identity manifest.",
    )?;
    let (std_tree_sha256, std_files) = tree_sha256(&manifest.std.path)?;
    mismatch(
        std_tree_sha256 == manifest.std.tree_sha256 && std_files == manifest.std.files,
        "The bundled standard library differs from its identity manifest.",
    )?;
    let mut version = Command::new(&executable);
    version.env_clear().arg("--version");
    let output = session.run("relax-version", &mut version)?;
    mismatch(
        super::super::process_passed(&output),
        "The Relax host did not report its version.",
    )?;
    let reported_version = output.stdout.trim().to_owned();
    mismatch(
        reported_version == pins.relax_provenance,
        "The Relax host reports another library provenance than the pin.",
    )?;
    let identity = Identity {
        executable,
        executable_sha256,
        manifest_sha256: sha256(&bytes),
        manifest_path,
        manifest,
        reported_version,
        std_tree_sha256,
        std_files,
        cpu: cpu(),
    };
    Ok(identity)
}

/// Check the manifest fields that the pins and this platform fix.
pub(crate) fn check_manifest(manifest: &Manifest, pins: &Pins, target: &str) -> Result<()> {
    mismatch(
        manifest.schema == 1,
        "The identity manifest uses an unknown schema.",
    )?;
    mismatch(
        manifest.source_repository == pins.source_repository
            && manifest.source_revision == pins.source_revision
            && manifest.source_hash == pins.source_hash,
        "The host was built from another Relax source than the pin.",
    )?;
    mismatch(
        manifest.relax_provenance == pins.relax_provenance,
        "The manifest names another Relax library provenance than the pin.",
    )?;
    mismatch(
        manifest.bootstrap.channel == pins.bootstrap_channel,
        "The host was built with another bootstrap toolchain than the pin.",
    )?;
    mismatch(
        manifest.check_first_variable == pins.check_first_variable,
        "The host reads another admission setting than the pin.",
    )?;
    mismatch(
        manifest.host.path == EXECUTABLE,
        "The identity manifest names an unexpected executable path.",
    )?;
    if manifest.target != target {
        return Err(UnsupportedHost(format!(
            "The Relax host targets {}, not this machine's {target}.",
            manifest.target
        ))
        .into());
    }
    mismatch(
        manifest.std.path.is_absolute() && manifest.source_path.is_absolute(),
        "The identity manifest names a relative standard library path.",
    )
}

fn cpu() -> Cpu {
    let Ok(text) = fs::read_to_string("/proc/cpuinfo") else {
        return Cpu {
            model: None,
            flags_sha256: None,
        };
    };
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_owned())
        })
    };
    Cpu {
        model: field("model name"),
        flags_sha256: field("flags").map(|flags| sha256(flags.as_bytes())),
    }
}

/// The tier and optimization configuration that one Relax execution requests.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// Relax's default: first calls compile at its baseline tier and hot code rises to O3.
    Default,
    /// `MAKEPAD_RUN_O3=0`: the O3 tier-up stays off.
    O3Off,
    /// `MAKEPAD_RUN_NO_CODEGEN=1`: every function runs in the threaded interpreter.
    Interpreter,
}

impl Profile {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::O3Off => "o3-off",
            Self::Interpreter => "interpreter",
        }
    }

    /// The environment that requests this profile from the pinned library.
    pub(crate) fn environment(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Default => &[],
            Self::O3Off => &[("MAKEPAD_RUN_O3", "0")],
            Self::Interpreter => &[("MAKEPAD_RUN_NO_CODEGEN", "1")],
        }
    }

    /// What the pinned API lets a run request, stated without rustc optimization names.
    pub(crate) fn requested(self) -> &'static str {
        match self {
            Self::Default => {
                "Baseline compilation at the first call, with background O3 builds of hot code."
            }
            Self::O3Off => "Baseline compilation at the first call, with the O3 tier-up disabled.",
            Self::Interpreter => {
                "The threaded interpreter for every function, without machine code."
            }
        }
    }
}

/// Relax's admission setting for live edits.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum Admission {
    /// The library default: `jit::CHECK_FIRST` stays false.
    Default,
    /// The host sets `jit::CHECK_FIRST` before the driver runs.
    CheckFirst,
}

impl Admission {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::CheckFirst => "check-first",
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Default => "0",
            Self::CheckFirst => "1",
        }
    }
}

/// The configuration of one Relax command, which is part of its evidence identity.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Configuration {
    pub(crate) profile: Profile,
    pub(crate) admission: Admission,
    /// Relax's disk cache stays off, so each run starts with a cold private compiler state.
    pub(crate) cache: String,
    pub(crate) cpu_cores: String,
    pub(crate) environment: BTreeMap<String, String>,
}

impl Configuration {
    pub(crate) fn new(profile: Profile, admission: Admission) -> Self {
        let mut environment = BTreeMap::new();
        environment.insert("MAKEPAD_RUN_CACHE".to_owned(), "off".to_owned());
        environment.insert("MAKEPAD_CPU_CORES".to_owned(), CPU_CORES.to_owned());
        environment.insert(
            "COMPILER_LAB_RELAX_CHECK_FIRST".to_owned(),
            admission.value().to_owned(),
        );
        for (name, value) in profile.environment() {
            environment.insert((*name).to_owned(), (*value).to_owned());
        }
        Self {
            profile,
            admission,
            cache: "off".to_owned(),
            cpu_cores: CPU_CORES.to_owned(),
            environment,
        }
    }
}

/// Build a host command with a cleared environment and private state under `work`.
///
/// `work` receives `home/` and `tmp/`; Relax writes its session logs and sockets there.
pub(crate) fn command(
    program: &Path,
    identity: &Identity,
    configuration: &Configuration,
    work: &Path,
) -> Result<Command> {
    let home = work.join("home");
    let temporary = work.join("tmp");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&temporary)?;
    let mut command = Command::new(program);
    command
        .env_clear()
        .current_dir(work)
        .env("HOME", &home)
        .env("TMPDIR", &temporary)
        .env("MAKEPAD_RUN_STD", &identity.manifest.std.path);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    for (name, value) in &configuration.environment {
        command.env(name, value);
    }
    Ok(command)
}

/// One `test <name> ... ok|FAILED` line of the Relax test driver.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct TestLine {
    pub(crate) name: String,
    pub(crate) passed: bool,
    pub(crate) milliseconds: Option<f64>,
}

/// The driver's closing summary: `test result: P passed; F failed. compiled N fns (...)`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Summary {
    pub(crate) passed: u64,
    pub(crate) failed: u64,
    pub(crate) compiled_functions: Option<u64>,
    pub(crate) code_bytes: Option<u64>,
    pub(crate) rir_instructions: Option<u64>,
    pub(crate) phase_milliseconds: BTreeMap<String, f64>,
}

/// The parsed output of `compiler-lab-relax-host test <file.rs>`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct TestRun {
    /// Program lines with the given prefix, in order, without the prefix.
    pub(crate) program: Vec<String>,
    pub(crate) tests: Vec<TestLine>,
    pub(crate) summary: Option<Summary>,
    /// The JSON text of a `report: {"kind":"panic",...}` crash report.
    pub(crate) panic_reports: Vec<String>,
    /// Rust error codes that the compiler reported, such as `E0308`.
    pub(crate) error_codes: Vec<String>,
    /// The driver stopped before a test ran because the source did not compile.
    pub(crate) rejected: bool,
    /// The host itself panicked outside the program.
    pub(crate) host_panic: Option<String>,
}

/// Parse the test driver's streams. `prefix` selects the program's own lines.
pub(crate) fn parse_test(stdout: &str, stderr: &str, prefix: &str) -> TestRun {
    let mut run = TestRun {
        program: Vec::new(),
        tests: Vec::new(),
        summary: None,
        panic_reports: Vec::new(),
        error_codes: Vec::new(),
        rejected: false,
        host_panic: None,
    };
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix(prefix) {
            run.program.push(rest.to_owned());
        } else if let Some(test) = test_line(line) {
            run.tests.push(test);
        } else if let Some(rest) = line.strip_prefix("test result: ") {
            run.summary = summary(rest);
        } else if let Some(report) = line.trim_start().strip_prefix("report: ") {
            run.panic_reports.push(report.to_owned());
        }
    }
    for line in stdout.lines().chain(stderr.lines()) {
        for code in error_codes(line) {
            if !run.error_codes.contains(&code) {
                run.error_codes.push(code);
            }
        }
    }
    run.rejected = stderr
        .lines()
        .any(|line| line.starts_with("error: could not compile") || line.starts_with("error: /"));
    run.host_panic = stderr
        .lines()
        .position(|line| line.starts_with("thread '") && line.contains("panicked at"))
        .map(|index| {
            stderr
                .lines()
                .skip(index)
                .take(2)
                .collect::<Vec<_>>()
                .join("\n")
        });
    run
}

fn test_line(line: &str) -> Option<TestLine> {
    let rest = line.strip_prefix("test ")?;
    let (name, verdict) = rest.split_once(" ... ")?;
    let (passed, timing) = match verdict.strip_prefix("ok") {
        Some(timing) => (true, timing),
        None => (false, verdict.strip_prefix("FAILED")?),
    };
    Some(TestLine {
        name: name.to_owned(),
        passed,
        milliseconds: milliseconds(timing),
    })
}

/// Program lines from a libtest binary run with `--nocapture`.
///
/// Libtest prints `test <name> ... ` before the test body runs, so the first program line follows
/// that header on the same line.
pub(crate) fn libtest_lines(stdout: &str, prefix: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|line| {
            line.strip_prefix(prefix).or_else(|| {
                let (_, rest) = line.strip_prefix("test ")?.split_once(" ... ")?;
                rest.strip_prefix(prefix)
            })
        })
        .map(str::to_owned)
        .collect()
}

/// Read `(12.5 ms)` as 12.5.
pub(crate) fn milliseconds(text: &str) -> Option<f64> {
    let inner = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    inner.strip_suffix(" ms")?.trim().parse().ok()
}

fn summary(rest: &str) -> Option<Summary> {
    let (counts, compiled) = rest
        .split_once(". ")
        .unwrap_or((rest.trim_end_matches('.'), ""));
    let (passed, failed) = counts.split_once("; ")?;
    let passed = passed.strip_suffix(" passed")?.parse().ok()?;
    let failed = failed
        .trim_end_matches('.')
        .strip_suffix(" failed")?
        .parse()
        .ok()?;
    let mut summary = Summary {
        passed,
        failed,
        compiled_functions: None,
        code_bytes: None,
        rir_instructions: None,
        phase_milliseconds: BTreeMap::new(),
    };
    if let Some(rest) = compiled.strip_prefix("compiled ") {
        let (functions, rest) = rest.split_once(" fns (")?;
        summary.compiled_functions = functions.parse().ok();
        let (sizes, phases) = rest.split_once("): ")?;
        let (bytes, instructions) = sizes.split_once(" bytes, ")?;
        summary.code_bytes = bytes.parse().ok();
        summary.rir_instructions = instructions.strip_suffix(" RIR insts")?.parse().ok();
        for phase in phases.split(", ") {
            let (name, value) = phase.trim().split_once(' ')?;
            let value = value.strip_suffix(" ms")?.parse().ok()?;
            summary.phase_milliseconds.insert(name.to_owned(), value);
        }
    }
    Some(summary)
}

/// Rust error codes in a diagnostic line: `error[E0506]` or `file:1:2: E0308: ...`.
pub(crate) fn error_codes(line: &str) -> Vec<String> {
    let mut codes = Vec::new();
    let bytes = line.as_bytes();
    let mut index = 0;
    while index + 5 <= bytes.len() {
        let candidate = &bytes[index..index + 5];
        let boundary_before = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        let boundary_after = bytes
            .get(index + 5)
            .is_none_or(|byte| !byte.is_ascii_alphanumeric());
        if candidate[0] == b'E'
            && candidate[1..].iter().all(u8::is_ascii_digit)
            && boundary_before
            && boundary_after
            && (line[..index].ends_with("error[") || line[index + 5..].starts_with(':'))
        {
            codes.push(line[index..index + 5].to_owned());
            index += 5;
        } else {
            index += 1;
        }
    }
    codes
}

/// A host or platform refusal of a requested profile, recognized from the host's own message.
pub(crate) fn unsupported_profile(output: &ProcessOutput) -> Option<String> {
    output
        .stderr
        .lines()
        .find(|line| line.contains("is supported on") && line.contains("only"))
        .map(|line| line.trim().to_owned())
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn file_sha256(path: &Path) -> Result<String> {
    let metadata = fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_file(),
        "{} is not a regular file",
        path.display()
    );
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Hash a directory as sorted `<sha256>  <relative path>` lines, as `nix/relax-build.py` does.
pub(crate) fn tree_sha256(root: &Path) -> Result<(String, u64)> {
    let mut entries = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)
            .with_context(|| format!("Read the directory {}", directory.display()))?
        {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            mismatch(
                !kind.is_symlink(),
                format!("The tree holds a symbolic link at {}", path.display()),
            )?;
            if kind.is_dir() {
                pending.push(path);
            } else {
                let relative = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("A tree path is not UTF-8")?
                    .replace(std::path::MAIN_SEPARATOR, "/");
                entries.push((relative, file_sha256(&path)?));
                anyhow::ensure!(
                    entries.len() <= MAX_TREE_FILES,
                    "The tree at {} holds too many files",
                    root.display()
                );
            }
        }
    }
    entries.sort();
    let mut text = String::new();
    for (relative, digest) in &entries {
        text.push_str(digest);
        text.push_str("  ");
        text.push_str(relative);
        text.push('\n');
    }
    Ok((sha256(text.as_bytes()), entries.len() as u64))
}

pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    anyhow::ensure!(length <= limit, "{} exceeds its byte limit", path.display());
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= limit,
        "{} exceeds its byte limit",
        path.display()
    );
    Ok(bytes)
}

/// A retained file: its path inside the evidence directory and its digest.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Artifact {
    pub(crate) path: String,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

/// Write bytes below the session root and return their retained identity.
pub(crate) fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<Artifact> {
    // Session.write creates the safe parent tree before the budget writer replaces this file.
    session.write(relative, &serde_json::Value::Null)?;
    let path = session.root.join(relative);
    session.budget.create_stdout(&path)?.write_all(bytes)?;
    session.check_storage()?;
    Ok(Artifact {
        path: relative.to_owned(),
        bytes: bytes.len() as u64,
        sha256: sha256(bytes),
    })
}

/// A random word from the operating system's hash seed source.
pub(crate) fn random_word() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// A verified-looking identity for unit tests that never runs a host.
#[cfg(test)]
pub(crate) fn fixture_identity() -> Identity {
    let pins = pins().expect("The pins parse");
    Identity {
        executable: PathBuf::from("/nix/store/host/bin/compiler-lab-relax-host"),
        executable_sha256: "1".repeat(64),
        manifest_path: PathBuf::from("/nix/store/host").join(MANIFEST),
        manifest_sha256: "2".repeat(64),
        manifest: Manifest {
            schema: 1,
            source_repository: pins.source_repository,
            source_revision: pins.source_revision,
            source_hash: pins.source_hash,
            source_path: PathBuf::from("/nix/store/source"),
            relax_provenance: pins.relax_provenance.clone(),
            host: ManifestHost {
                path: EXECUTABLE.into(),
                sha256: "1".repeat(64),
                source: BTreeMap::new(),
            },
            std: ManifestStd {
                path: PathBuf::from("/nix/store/source/libs/relax/compiler/std"),
                tree_sha256: "3".repeat(64),
                files: 1,
            },
            bootstrap: Bootstrap {
                channel: pins.bootstrap_channel,
                rustc: String::new(),
            },
            target: "x86_64-unknown-linux-gnu".into(),
            check_first_variable: pins.check_first_variable,
            licenses: Vec::new(),
        },
        reported_version: pins.relax_provenance,
        std_tree_sha256: "3".repeat(64),
        std_files: 1,
        cpu: Cpu {
            model: None,
            flags_sha256: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pins_parse_and_name_the_project_toolchain() {
        let pins = pins().unwrap();
        assert_eq!(pins.bootstrap_channel, crate::PINNED_RUST);
        assert_eq!(pins.source_revision.len(), 40);
        assert!(pins.source_hash.starts_with("sha256-"));
        assert!(pins.relax_provenance.starts_with("makepad run "));
    }

    #[test]
    fn a_passing_test_run_keeps_program_lines_and_the_compiler_summary() {
        let stdout = "boot: load+parse+resolve 52.73 ms, signatures/layouts 39.17 ms; 1 tests\n\
            compiler-lab-relax backend=relax domain=0\n\
            compiler-lab-relax value=7\n\
            test test_crate::compiler_lab_case ... ok (80.68 ms)\n\
            test result: 1 passed; 0 failed. compiled 146 fns (26676 bytes, 5932 RIR insts): typeck 8.67 ms, lower 12.57 ms, opt 30.79 ms, codegen 10.52 ms\n";
        let run = parse_test(stdout, "makepad test: 0 warnings\n", "compiler-lab-relax ");
        assert_eq!(run.program, ["backend=relax domain=0", "value=7"]);
        assert_eq!(
            run.tests,
            [TestLine {
                name: "test_crate::compiler_lab_case".into(),
                passed: true,
                milliseconds: Some(80.68),
            }]
        );
        let summary = run.summary.unwrap();
        assert_eq!((summary.passed, summary.failed), (1, 0));
        assert_eq!(summary.compiled_functions, Some(146));
        assert_eq!(summary.code_bytes, Some(26676));
        assert_eq!(summary.rir_instructions, Some(5932));
        assert_eq!(summary.phase_milliseconds["codegen"], 10.52);
        assert!(!run.rejected);
        assert!(run.error_codes.is_empty());
    }

    #[test]
    fn a_rejected_source_keeps_its_error_codes() {
        let stderr = "/w/typeerr.rs:2:26: E0308: mismatched types: expected `u32`, found `u64`\n\
            makepad test: 0 warnings\n\
            error: could not compile `typeerr.rs` (test) due to 1 previous error: no test ran\n";
        let run = parse_test("", stderr, "compiler-lab-relax ");
        assert!(run.rejected);
        assert_eq!(run.error_codes, ["E0308"]);
        assert!(run.summary.is_none());
        let borrow = parse_test(
            "",
            "error[E0506]: cannot assign to `x` because it is borrowed\n",
            "x",
        );
        assert_eq!(borrow.error_codes, ["E0506"]);
    }

    #[test]
    fn error_codes_need_a_diagnostic_position() {
        assert!(error_codes("value E0308 is a word").is_empty());
        assert_eq!(error_codes("error[E0061]: this function"), ["E0061"]);
        assert_eq!(error_codes("a.rs:3:4: E0004: non-exhaustive"), ["E0004"]);
    }

    #[test]
    fn a_failed_test_keeps_its_panic_report() {
        let stdout = "test test_crate::case ... FAILED (90.57 ms)\n  report: {\"kind\":\"panic\"}\n\
            test result: 0 passed; 1 failed. compiled 114 fns (18664 bytes, 4202 RIR insts): typeck 9.98 ms, lower 14.30 ms, opt 28.26 ms, codegen 9.39 ms\n";
        let run = parse_test(stdout, "", "compiler-lab-relax ");
        assert!(!run.tests[0].passed);
        assert_eq!(run.panic_reports, ["{\"kind\":\"panic\"}"]);
        assert_eq!(run.summary.unwrap().failed, 1);
    }

    #[test]
    fn a_host_panic_is_separate_from_a_program_panic() {
        let stderr = "\nthread 'main' (160001) panicked at /x/jit.rs:4873:17:\nmakepad run: MAKEPAD_RUN_NO_CODEGEN is supported on arm64 Apple targets only\n";
        let run = parse_test("", stderr, "compiler-lab-relax ");
        assert!(run.host_panic.unwrap().contains("supported on arm64"));
        let output = ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Failure,
            exit_code: Some(101),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: stderr.to_owned(),
            elapsed_ms: 0,
        };
        assert!(unsupported_profile(&output).is_some());
    }

    #[test]
    fn the_tree_digest_matches_the_build_script_definition() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("core")).unwrap();
        fs::write(directory.path().join("core/lib.rs"), b"a").unwrap();
        fs::write(directory.path().join("README"), b"b").unwrap();
        let (digest, files) = tree_sha256(directory.path()).unwrap();
        let text = format!("{}  README\n{}  core/lib.rs\n", sha256(b"b"), sha256(b"a"));
        assert_eq!(files, 2);
        assert_eq!(digest, sha256(text.as_bytes()));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_tree_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/", directory.path().join("root")).unwrap();
        let error = tree_sha256(directory.path()).unwrap_err();
        assert_eq!(error_outcome(&error), Outcome::Unverified);
    }

    fn manifest() -> Manifest {
        let pins = pins().unwrap();
        Manifest {
            schema: 1,
            source_repository: pins.source_repository,
            source_revision: pins.source_revision,
            source_hash: pins.source_hash,
            source_path: PathBuf::from("/nix/store/source"),
            relax_provenance: pins.relax_provenance,
            host: ManifestHost {
                path: EXECUTABLE.into(),
                sha256: "0".repeat(64),
                source: BTreeMap::new(),
            },
            std: ManifestStd {
                path: PathBuf::from("/nix/store/source/libs/relax/compiler/std"),
                tree_sha256: "0".repeat(64),
                files: 1,
            },
            bootstrap: Bootstrap {
                channel: pins.bootstrap_channel,
                rustc: String::new(),
            },
            target: "x86_64-unknown-linux-gnu".into(),
            check_first_variable: pins.check_first_variable,
            licenses: Vec::new(),
        }
    }

    #[test]
    fn a_manifest_from_another_source_or_toolchain_is_unverified() {
        let pins = pins().unwrap();
        check_manifest(&manifest(), &pins, "x86_64-unknown-linux-gnu").unwrap();
        let mut other = manifest();
        other.source_revision = "0".repeat(40);
        let error = check_manifest(&other, &pins, "x86_64-unknown-linux-gnu").unwrap_err();
        assert_eq!(error_outcome(&error), Outcome::Unverified);
        let mut other = manifest();
        other.bootstrap.channel = "1.98.0".into();
        let error = check_manifest(&other, &pins, "x86_64-unknown-linux-gnu").unwrap_err();
        assert_eq!(error_outcome(&error), Outcome::Unverified);
        let mut other = manifest();
        other.relax_provenance = "makepad run other".into();
        let error = check_manifest(&other, &pins, "x86_64-unknown-linux-gnu").unwrap_err();
        assert_eq!(error_outcome(&error), Outcome::Unverified);
    }

    #[test]
    fn a_manifest_for_another_target_is_unsupported() {
        let pins = pins().unwrap();
        let error = check_manifest(&manifest(), &pins, "aarch64-apple-darwin").unwrap_err();
        assert_eq!(error_outcome(&error), Outcome::Unsupported);
    }

    #[test]
    fn profiles_request_the_documented_environment() {
        let configuration = Configuration::new(Profile::O3Off, Admission::CheckFirst);
        assert_eq!(configuration.environment["MAKEPAD_RUN_O3"], "0");
        assert_eq!(
            configuration.environment["COMPILER_LAB_RELAX_CHECK_FIRST"],
            "1"
        );
        assert_eq!(configuration.environment["MAKEPAD_RUN_CACHE"], "off");
        let interpreter = Configuration::new(Profile::Interpreter, Admission::Default);
        assert_eq!(interpreter.environment["MAKEPAD_RUN_NO_CODEGEN"], "1");
        assert_eq!(
            interpreter.environment["COMPILER_LAB_RELAX_CHECK_FIRST"],
            "0"
        );
    }
}

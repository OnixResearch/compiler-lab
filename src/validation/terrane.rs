//! Optional pinned Terrane checks with explicit local proof scope.

mod proof;
mod runtime;
mod source;

use super::{CommonOptions, Outcome, Session, hash_file, process_passed};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const PINS: &[u8] = include_bytes!("terrane/pins.json");
const NON_CLAIMS: [&str; 7] = [
    "No compiler correctness proof.",
    "No complete Wasm execution semantics.",
    "No extension of compiler-lab evaluator proof bounds.",
    "No proof transfer from Terrane receipts or metadata.",
    "No verifier soundness or operating-system correctness proof.",
    "No release eligibility or downstream authority.",
    "Runtime agreement covers only the recorded concrete inputs.",
];

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Setup record from the explicit pinned Terrane installation.
    #[arg(long, default_value = ".tools/terrane/identity.json")]
    pub setup: PathBuf,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    /// Each case contains boundary pairs and seeded operand pairs.
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub cases: u32,
    /// Also check the standalone Wasm source without legacy postcondition mode.
    #[arg(long)]
    pub include_wasm: bool,
}

#[derive(Debug, Deserialize)]
struct Pins {
    schema: u32,
    source_repository: String,
    source_revision: String,
    source_url: String,
    source_sha256: String,
    verus_version: String,
    verus_commit: String,
    runtime_channel: String,
    runtime_rustc_commit: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    schema: u32,
    source_root: PathBuf,
    source_archive: PathBuf,
    cargo_home: PathBuf,
    rust_root: PathBuf,
    verus_root: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
struct Artifact {
    path: PathBuf,
    bytes: u64,
    blake3: String,
}

#[derive(Serialize)]
struct ToolEvidence {
    runtime_channel: String,
    runtime_rustc_commit: String,
    verifier_version: String,
    verifier_commit: String,
    rustc_version: String,
    verifier_identity: serde_json::Value,
    artifacts: BTreeMap<String, Artifact>,
    trust: &'static str,
}

impl ToolEvidence {
    fn check(&self) -> Result<()> {
        for tool in self.artifacts.values() {
            ensure!(
                artifact(&tool.path)?.blake3 == tool.blake3,
                "A trusted tool artifact changed"
            );
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    detail: String,
    scope: &'static str,
    source: Option<source::Evidence>,
    source_unchanged: bool,
    tools: Option<ToolEvidence>,
    checker_control: Option<proof::Control>,
    surfaces: Vec<proof::Case>,
    runtime: Option<runtime::RuntimeReport>,
    lab_sources: Vec<Artifact>,
    non_claims: [&'static str; 7],
    command_evidence: Vec<Artifact>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        detail: String::new(),
        scope: "Fresh Terrane-local proofs and a six-operation semantic bridge. Concrete runtime comparisons remain separate. Default compiler and proof lanes remain unchanged.",
        source: None,
        source_unchanged: false,
        tools: None,
        checker_control: None,
        surfaces: vec![],
        runtime: None,
        lab_sources: vec![],
        non_claims: NON_CLAIMS,
        command_evidence: vec![],
    };
    match execute(&options, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = super::sentence(format!("{error:#}"));
            for surface in &mut report.surfaces {
                surface.admitted = false;
            }
        }
    }
    collect_artifacts(&session.root.join("commands"), &mut report.command_evidence)?;
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    let pins: Pins = serde_json::from_slice(PINS)?;
    ensure!(
        pins.schema == 1 && pins.source_revision.len() == 40 && pins.source_sha256.len() == 64,
        "The Terrane pins are not valid"
    );
    write_bytes(session, "pins.json", PINS)?;
    report.lab_sources.push(write_bytes(
        session,
        "source/compiler_lab_integer.rs",
        include_bytes!("../integer.rs"),
    )?);
    report
        .lab_sources
        .push(artifact(&std::env::current_exe()?)?);
    let setup_bytes = read_bounded(&options.setup, 64 * 1024)
        .context("Read the Terrane setup record. Run python3 nix/setup-terrane.py first")?;
    let setup: Setup = serde_json::from_slice(&setup_bytes)?;
    ensure!(setup.schema == 1, "The Terrane setup schema is unsupported");
    for path in [
        &setup.source_root,
        &setup.source_archive,
        &setup.cargo_home,
        &setup.rust_root,
        &setup.verus_root,
    ] {
        ensure!(path.is_absolute(), "Terrane setup paths must be absolute");
    }
    write_bytes(session, "setup.json", &setup_bytes)?;
    let (snapshot, source) = source::Snapshot::authenticate(session, &setup, &pins)?;
    report.source = Some(source);
    report.tools = Some(tools(session, &setup, &pins)?);
    report.checker_control = Some(proof::control(session, &setup, &pins)?);
    snapshot.check()?;
    report
        .surfaces
        .push(proof::arithmetic(session, &snapshot, &setup, &pins)?);
    report
        .surfaces
        .push(proof::provenance(session, &snapshot, &setup, &pins)?);
    if options.include_wasm {
        report
            .surfaces
            .push(proof::wasm(session, &snapshot, &setup, &pins)?);
    }
    snapshot.check()?;
    report
        .tools
        .as_ref()
        .context("Tool evidence is absent")?
        .check()?;
    report.runtime = Some(runtime::run(
        session,
        snapshot.root(),
        &setup,
        options.seed,
        options.cases,
    )?);
    snapshot.check()?;
    report
        .tools
        .as_ref()
        .context("Tool evidence is absent")?
        .check()?;
    report.source_unchanged = true;
    let runtime_passed = report
        .runtime
        .as_ref()
        .is_some_and(|runtime| runtime.outcome == Outcome::Pass);
    let control_passed = report
        .checker_control
        .as_ref()
        .is_some_and(|control| control.expected_rejection);
    for surface in &mut report.surfaces {
        surface.admitted = control_passed
            && surface.frontend.outcome == Outcome::Pass
            && surface.proof.outcome == Outcome::Pass
            && (surface.surface != "arithmetic" || runtime_passed);
    }
    let passed =
        runtime_passed && control_passed && report.surfaces.iter().all(|surface| surface.admitted);
    report.detail = if passed {
        "Fresh local proofs and concrete arithmetic comparisons passed. No upstream metadata established proof success.".into()
    } else {
        let mut reasons = Vec::new();
        let mut runtime_cause = None;
        if let Some(runtime) = &report.runtime
            && runtime.outcome != Outcome::Pass
        {
            reasons.push(runtime_reason(runtime.outcome, options.common.timeout_ms));
            let cause = runtime.detail.trim();
            if !cause.is_empty() {
                runtime_cause = Some(cause.to_owned());
            }
        }
        if !control_passed {
            reasons.push("no checker control rejection".to_owned());
        }
        for surface in report.surfaces.iter().filter(|surface| {
            !surface.admitted
                && (surface.frontend.outcome != Outcome::Pass
                    || surface.proof.outcome != Outcome::Pass)
        }) {
            reasons.push(format!(
                "{} frontend {}, proof {}",
                surface.surface,
                surface.frontend.outcome.label(),
                surface.proof.outcome.label()
            ));
        }
        if reasons.is_empty() {
            reasons.push("no admitted surface".to_owned());
        }
        let timed_out = report
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.outcome == Outcome::Timeout);
        evidence_detail(&reasons, runtime_cause.as_deref(), timed_out)
    };
    Ok(if passed {
        Outcome::Pass
    } else {
        non_pass_outcome(report)
    })
}

/// A refused runtime names its outcome and the bound that the caller set.
fn runtime_reason(outcome: Outcome, bound_ms: u64) -> String {
    let hint = timeout_hint(outcome, bound_ms);
    format!("runtime {}{hint}", outcome.label())
}

/// A refused runtime names its outcome and the bound.
#[test]
fn a_refused_runtime_names_its_outcome() {
    assert_eq!(runtime_reason(Outcome::Fail, 30_000), "runtime fail");
    assert_eq!(
        runtime_reason(Outcome::Timeout, 30_000),
        "runtime timeout within the 30000 ms bound"
    );
}

/// A timeout names the bound that the caller set.
fn timeout_hint(outcome: Outcome, bound_ms: u64) -> String {
    match outcome {
        Outcome::Timeout => format!(" within the {bound_ms} ms bound"),
        _ => String::new(),
    }
}

fn non_pass_outcome(report: &Report) -> Outcome {
    let outcomes = report
        .surfaces
        .iter()
        .flat_map(|surface| [surface.frontend.outcome, surface.proof.outcome])
        .chain(report.runtime.iter().map(|runtime| runtime.outcome))
        .chain(
            report
                .checker_control
                .iter()
                .map(|control| Outcome::from_process(&control.process)),
        );
    for outcome in outcomes {
        if !matches!(outcome, Outcome::Pass | Outcome::Fail | Outcome::Unverified) {
            return outcome;
        }
    }
    Outcome::Fail
}

fn tools(session: &mut Session, setup: &Setup, pins: &Pins) -> Result<ToolEvidence> {
    for root in [&setup.rust_root, &setup.verus_root] {
        let root = root.canonicalize().with_context(|| {
            format!("Resolve the installed Terrane tool root at {}. Run nix/setup-terrane.py to restore tools.", root.display())
        })?;
        ensure!(
            root.parent() == Some(Path::new("/nix/store")),
            "Terrane tools must use installed Nix store roots"
        );
    }
    let rustc = setup.rust_root.join("bin/rustc");
    let mut command = Command::new(&rustc);
    command.env_clear().args(["-vV"]).current_dir(&session.root);
    let rustc_version = session.run("terrane-runtime-compiler-identity", &mut command)?;
    ensure!(
        process_passed(&rustc_version),
        "The runtime compiler identity command failed"
    );
    let expected_commit = format!("commit-hash: {}", pins.runtime_rustc_commit);
    ensure!(
        rustc_version
            .stdout
            .lines()
            .any(|line| line == expected_commit),
        "The runtime Rust compiler commit differs"
    );
    let verifier = setup.verus_root.join("bin/terrane-verus");
    let mut command = Command::new(&verifier);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["--version", "--output-json"])
        .current_dir(&session.root);
    let version = session.run("terrane-verifier-identity", &mut command)?;
    ensure!(
        process_passed(&version),
        "The Verus identity command failed"
    );
    let verifier_identity: serde_json::Value = serde_json::from_str(&version.stdout)?;
    ensure!(
        verifier_identity["verus"]["version"].as_str() == Some(&pins.verus_version)
            && verifier_identity["verus"]["commit"].as_str() == Some(&pins.verus_commit),
        "The pinned Verus identity differs"
    );
    let mut artifacts = BTreeMap::new();
    for (name, path) in [
        ("rustc".to_owned(), rustc),
        ("cargo".to_owned(), setup.rust_root.join("bin/cargo")),
        ("runtime-cc".to_owned(), setup.rust_root.join("bin/cc")),
        ("verus-wrapper".to_owned(), verifier),
    ] {
        artifacts.insert(name, artifact(&path)?);
    }
    let library = setup.verus_root.join("libexec/verus");
    for name in [
        "rust_verify".to_owned(),
        "z3".to_owned(),
        "version.json".to_owned(),
        "vstd.vir".to_owned(),
        "libvstd.rlib".to_owned(),
        "libverus_builtin.rlib".to_owned(),
        format!("libverus_builtin_macros{}", std::env::consts::DLL_SUFFIX),
        format!(
            "libverus_state_machines_macros{}",
            std::env::consts::DLL_SUFFIX
        ),
    ] {
        artifacts.insert(name.clone(), artifact(&library.join(name))?);
    }
    Ok(ToolEvidence {
        runtime_channel: pins.runtime_channel.clone(),
        runtime_rustc_commit: pins.runtime_rustc_commit.clone(),
        verifier_version: pins.verus_version.clone(),
        verifier_commit: pins.verus_commit.clone(),
        rustc_version: rustc_version.stdout,
        verifier_identity,
        artifacts,
        trust: "The Nix store, Rust compiler, Verus, bundled vstd, Z3, Cargo dependencies, and host remain trusted. Binary hashes identify the observed tools.",
    })
}

fn artifact(path: &Path) -> Result<Artifact> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("Read evidence metadata at {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "An evidence artifact is not a regular file: {}",
        path.display()
    );
    Ok(Artifact {
        path: path.to_owned(),
        bytes: metadata.len(),
        blake3: hash_file(path)?,
    })
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<Artifact> {
    let relative = Path::new(relative);
    super::safe_relative(relative)?;
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The evidence file has no parent")?)?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    session.check_storage()?;
    artifact(&path)
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .with_context(|| format!("The Terrane evidence is absent at {}", path.display()))?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "The evidence file exceeds its size bound: {}",
        path.display()
    );
    Ok(bytes)
}

fn collect_artifacts(directory: &Path, artifacts: &mut Vec<Artifact>) -> Result<()> {
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "Command evidence contains a symbolic link"
        );
        if metadata.is_dir() {
            collect_artifacts(&path, artifacts)?;
        } else {
            artifacts.push(artifact(&path)?);
        }
    }
    artifacts.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(())
}

/// A failing report names its missing evidence, and the runtime cause keeps one final stop.
fn evidence_detail(reasons: &[String], runtime_cause: Option<&str>, timed_out: bool) -> String {
    let mut detail = format!("Required evidence is absent: {}.", reasons.join(", "));
    if let Some(cause) = runtime_cause {
        detail.push_str(&format!(" {cause}"));
    }
    if timed_out {
        detail.push_str(" Raise --timeout-ms to give the runtime more time.");
    }
    super::sentence(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A runtime cause keeps the detail to one final stop.
    #[test]
    fn a_runtime_cause_ends_the_terrane_detail() {
        let reasons = vec!["runtime timeout, raise --timeout-ms".to_owned()];
        let detail = evidence_detail(&reasons, Some("The runtime stopped early"), false);
        assert!(detail.ends_with('.'), "{detail}");
        assert!(!detail.ends_with(".."), "{detail}");
        assert!(detail.contains("The runtime stopped early."), "{detail}");
        let timed = evidence_detail(&reasons, None, true);
        assert!(timed.ends_with('.'), "{timed}");
        assert!(timed.contains("raise --timeout-ms"), "{timed}");
    }

    /// A timeout hint names the caller's bound.
    #[test]
    fn a_timeout_hint_names_the_bound() {
        assert_eq!(
            timeout_hint(Outcome::Timeout, 30000),
            " within the 30000 ms bound"
        );
        assert_eq!(timeout_hint(Outcome::Fail, 30000), "");
        assert_eq!(timeout_hint(Outcome::Unavailable, 900), "");
    }
}

//! Optional Makepad Relax comparisons through a pinned process host.
//!
//! Relax compiles and executes Rust source with its own front end and JIT. A successful host
//! process therefore proves nothing by itself. Each case runs as a single-file test under the
//! verified host, and an execution counts only when the program reports Relax's own standard
//! library and echoes this run's nonce, and the driver reports the functions that it compiled.
//! The nonce is also the last input pair, so the independent evaluator checks it as well.

pub(crate) mod host;

use super::{CommonOptions, Outcome, Session, Toolchain, process_passed};
use crate::case::{Case, MAX_STEPS, generate};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, bail};
pub use host::{Admission, Profile};
use host::{Artifact, Configuration, Identity, TestRun};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The prefix of the program's own output lines.
const PREFIX: &str = "compiler-lab-relax ";
/// The test function in every emitted case.
const TEST: &str = "compiler_lab_case";
const MAX_REPORT: u64 = 64 * 1024 * 1024;
/// The deadline of the timeout control, far below any default deadline.
const CONTROL_TIMEOUT: Duration = Duration::from_millis(3000);
const UNSUPPORTED_CASE_FEATURES: [&str; 2] = ["buffers", "contracts"];
/// What every case input excludes, so a report names the boundaries that its evidence covers.
const BOUNDARIES: [(&str, &str); 3] = [
    (
        "inputs",
        "Each case is one source file. No Cargo manifest, lockfile, feature, or build script takes part.",
    ),
    (
        "native_shims",
        "No case links a native crate or C library, and the host leaves --allow-c off.",
    ),
    (
        "cache",
        "MAKEPAD_RUN_CACHE=off, so Relax's disk cache neither serves nor records code.",
    ),
];

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the pinned Relax host executable from `nix build .#relax-host`.
    #[arg(long)]
    pub host: PathBuf,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100000))]
    pub cases: u32,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
    /// Compare these Relax tier profiles on identical inputs.
    #[arg(
        long,
        value_enum,
        value_delimiter = ',',
        default_value = "default,o3-off"
    )]
    pub profiles: Vec<Profile>,
    /// Re-execute the retained subjects of an earlier report directory.
    #[arg(long, conflicts_with_all = ["seed", "cases", "size"])]
    pub replay: Option<PathBuf>,
}

/// The outcome of one execution or control, kept separate from the report outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CaseOutcome {
    Pass,
    WrongResult,
    /// Relax's checker or front end refused the source before a test ran.
    Rejected,
    /// The host stopped without a test verdict.
    CompilerFailure,
    /// The program ran under the driver and failed, such as with a panic.
    ExecutionFailure,
    MalformedOutput,
    Timeout,
    StorageLimit,
    Unavailable,
    Unsupported,
    /// The output lacks proof that Relax compiled and ran this source.
    Unverified,
    /// Retained evidence names another subject, tool, target, or configuration.
    Stale,
    /// The direct rustc reference disagrees with the independent evaluator.
    ReferenceFailure,
}

/// What a run observed about its execution tier.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct ObservedTier {
    pub(crate) state: String,
    pub(crate) detail: String,
    pub(crate) compiled_functions: Option<u64>,
    pub(crate) code_bytes: Option<u64>,
    pub(crate) rir_instructions: Option<u64>,
}

/// The identity that decides whether retained execution evidence can stand for a new run.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct EvidenceKey {
    pub(crate) source_sha256: String,
    pub(crate) std_tree_sha256: String,
    pub(crate) host_sha256: String,
    pub(crate) relax_provenance: String,
    pub(crate) target: String,
    pub(crate) cpu_model: Option<String>,
    pub(crate) cpu_flags_sha256: Option<String>,
    pub(crate) configuration: Configuration,
}

impl EvidenceKey {
    pub(crate) fn new(
        source_sha256: &str,
        identity: &Identity,
        configuration: &Configuration,
    ) -> Self {
        Self {
            source_sha256: source_sha256.to_owned(),
            std_tree_sha256: identity.std_tree_sha256.clone(),
            host_sha256: identity.executable_sha256.clone(),
            relax_provenance: identity.reported_version.clone(),
            target: identity.manifest.target.clone(),
            cpu_model: identity.cpu.model.clone(),
            cpu_flags_sha256: identity.cpu.flags_sha256.clone(),
            configuration: configuration.clone(),
        }
    }

    pub(crate) fn sha256(&self) -> String {
        host::sha256(&serde_json::to_vec(self).expect("A key serializes"))
    }
}

/// Decide whether retained evidence can stand for the current run: name the first changed part.
pub(crate) fn reuse(retained: &EvidenceKey, current: &EvidenceKey) -> Result<(), &'static str> {
    if retained.source_sha256 != current.source_sha256 {
        Err("source")
    } else if retained.std_tree_sha256 != current.std_tree_sha256 {
        Err("std")
    } else if retained.host_sha256 != current.host_sha256
        || retained.relax_provenance != current.relax_provenance
    {
        Err("host")
    } else if retained.target != current.target
        || retained.cpu_model != current.cpu_model
        || retained.cpu_flags_sha256 != current.cpu_flags_sha256
    {
        Err("target")
    } else if retained.configuration != current.configuration {
        Err("configuration")
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Execution {
    pub(crate) compiler: String,
    pub(crate) profile: Option<Profile>,
    pub(crate) configuration: Option<Configuration>,
    pub(crate) requested_tier: Option<String>,
    pub(crate) observed_tier: Option<ObservedTier>,
    /// The command archive label under `commands/`.
    pub(crate) command: Option<String>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) elapsed_ms: Option<u64>,
    pub(crate) test: Option<TestRun>,
    pub(crate) outputs: Vec<u64>,
    pub(crate) backend: Option<String>,
    pub(crate) backend_verified: bool,
    pub(crate) agrees_with_reference: Option<bool>,
    pub(crate) evidence_key: Option<EvidenceKey>,
    pub(crate) evidence_sha256: Option<String>,
    pub(crate) outcome: CaseOutcome,
    pub(crate) detail: String,
}

impl Execution {
    fn new(compiler: &str) -> Self {
        Self {
            compiler: compiler.to_owned(),
            profile: None,
            configuration: None,
            requested_tier: None,
            observed_tier: None,
            command: None,
            exit_code: None,
            elapsed_ms: None,
            test: None,
            outputs: Vec::new(),
            backend: None,
            backend_verified: false,
            agrees_with_reference: None,
            evidence_key: None,
            evidence_sha256: None,
            outcome: CaseOutcome::Unverified,
            detail: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Reduction {
    pub(crate) status: String,
    pub(crate) detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CaseRecord {
    pub(crate) name: String,
    pub(crate) seed: u64,
    pub(crate) case: Artifact,
    pub(crate) source: Artifact,
    /// The fresh input pair of this run; its output proves this source ran.
    pub(crate) nonce: [u64; 2],
    pub(crate) expected: Vec<u64>,
    pub(crate) reference: Execution,
    pub(crate) relax: Vec<Execution>,
    pub(crate) outcome: CaseOutcome,
    pub(crate) reduction: Option<Reduction>,
    /// Replay only: how each retained execution relates to its new execution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) retained: Vec<RetainedEvidence>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RetainedEvidence {
    pub(crate) profile: Option<Profile>,
    pub(crate) evidence_sha256: Option<String>,
    /// `reproduced`, `diverged`, or `stale` with the changed part in `detail`.
    pub(crate) relation: String,
    pub(crate) detail: String,
}

#[derive(Clone, Debug, Serialize)]
struct ProfileRecord {
    profile: Profile,
    requested: &'static str,
    environment: Vec<(String, String)>,
    selected: bool,
    support: String,
    detail: String,
}

#[derive(Clone, Debug, Serialize)]
struct Control {
    name: &'static str,
    purpose: &'static str,
    expected: CaseOutcome,
    observed: CaseOutcome,
    passed: bool,
    detail: String,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    detail: String,
    scope: &'static str,
    non_claims: [&'static str; 5],
    pins: Option<Artifact>,
    identity: Option<Identity>,
    identity_after: Option<Identity>,
    identity_unchanged: bool,
    reference: Option<Toolchain>,
    profiles: Vec<ProfileRecord>,
    unsupported_case_features: [&'static str; 2],
    boundaries: [(&'static str, &'static str); 3],
    replay_of: Option<PathBuf>,
    cases: Vec<CaseRecord>,
    controls: Vec<Control>,
}

/// The retained report fields that a replay reads.
#[derive(Deserialize)]
struct RetainedReport {
    schema: u32,
    cases: Vec<CaseRecord>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut common = options.common.clone();
    if host::native_target().is_none() {
        common.check_lifecycle = false;
    }
    let mut session = common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        detail: String::new(),
        scope: "Generated scalar integer cases as single-file tests under the pinned Relax host, compared with the independent evaluator and a direct rustc reference.",
        non_claims: [
            "No universal Rust conformance claim.",
            "No borrow-check soundness claim beyond the executed controls.",
            "No proof of generated machine code.",
            "No claim that a function reached a named tier; the driver reports compile totals only.",
            "No Relax warm-cache measurement; each run disables Relax's disk cache.",
        ],
        pins: None,
        identity: None,
        identity_after: None,
        identity_unchanged: false,
        reference: None,
        profiles: Vec::new(),
        unsupported_case_features: UNSUPPORTED_CASE_FEATURES,
        boundaries: BOUNDARIES,
        replay_of: options.replay.clone(),
        cases: Vec::new(),
        controls: Vec::new(),
    };
    if host::native_target().is_none() {
        report.outcome = Outcome::Unsupported;
        report.detail = "The pinned Relax host is set up for native x86_64 Linux only.".into();
        return session.finish(&report, false);
    }
    let result = execute(&options, &mut session, &mut report);
    match result {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = host::error_outcome(&error);
            report.detail = format!("{error:#}");
        }
    }
    if let Some(before) = report.identity.clone() {
        match host::resolve(&mut session, &options.host) {
            Ok(after) => {
                report.identity_unchanged = after == before;
                report.identity_after = Some(after);
                if !report.identity_unchanged {
                    report.detail = "The Relax host identity changed during the run.".into();
                    report.outcome = Outcome::Fail;
                }
            }
            Err(error) => {
                report.outcome = host::error_outcome(&error);
                report.detail = format!("Recheck the Relax host: {error:#}");
            }
        }
    }
    let passed = report.outcome == Outcome::Pass && report.identity_unchanged;
    session.finish(&report, passed)
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    report.pins = Some(host::write_bytes(session, "pins.json", host::PINS)?);
    let identity = host::resolve(session, &options.host)?;
    session.write("identity.json", &identity)?;
    report.identity = Some(identity.clone());
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    report.reference = Some(toolchain.clone());
    report.profiles = probe_profiles(session, &identity, &options.profiles)?;
    let selected: Vec<Profile> = report
        .profiles
        .iter()
        .filter(|record| record.selected && record.support != "unsupported")
        .map(|record| record.profile)
        .collect();
    if selected.is_empty() {
        report.detail = "No selected profile is supported on this host.".into();
        return Ok(Outcome::Unsupported);
    }
    let subjects = match &options.replay {
        Some(directory) => retained_subjects(session, directory)?,
        None => generated_subjects(session, options)?,
    };
    for subject in subjects {
        let record = compare_case(session, &identity, &toolchain, &selected, subject)?;
        let stop = matches!(
            record.outcome,
            CaseOutcome::Timeout | CaseOutcome::StorageLimit | CaseOutcome::Unavailable
        );
        report.cases.push(record);
        if stop {
            break;
        }
        session.check_storage()?;
    }
    report.controls = controls(session, &identity, &toolchain, &report.cases)?;
    let unsupported_selection = report
        .profiles
        .iter()
        .any(|record| record.selected && record.support == "unsupported");
    let cases_pass = !report.cases.is_empty()
        && report.cases.iter().all(|case| {
            case.outcome == CaseOutcome::Pass
                && case
                    .retained
                    .iter()
                    .all(|retained| retained.relation != "diverged")
        });
    let controls_pass = report.controls.iter().all(|control| control.passed);
    Ok(if !(cases_pass && controls_pass) {
        Outcome::Fail
    } else if unsupported_selection {
        report.detail = "A selected profile is unsupported on this host.".into();
        Outcome::Unsupported
    } else {
        Outcome::Pass
    })
}

/// One subject to compare: a validated case with its exact emitted source.
struct Subject {
    name: String,
    case: Case,
    source: String,
    nonce: [u64; 2],
    retained: Option<CaseRecord>,
}

fn generated_subjects(session: &Session, options: &Options) -> Result<Vec<Subject>> {
    anyhow::ensure!(
        (3..=MAX_STEPS as u32).contains(&options.size),
        "The case size must be 3 through 256."
    );
    let mut subjects = Vec::new();
    for index in 0..options.cases {
        let case = generate(
            options.seed.wrapping_add(u64::from(index)),
            options.size as usize,
        );
        case.validate()?;
        let nonce = [host::random_word(), host::random_word()];
        let source = relax_source(&case, nonce)?;
        subjects.push(Subject {
            name: format!("case-{index:06}"),
            case,
            source,
            nonce,
            retained: None,
        });
        session.check_storage()?;
    }
    Ok(subjects)
}

/// Read a retained report and its exact subjects. A changed retained file is refused.
fn retained_subjects(session: &mut Session, directory: &Path) -> Result<Vec<Subject>> {
    let directory = directory
        .canonicalize()
        .with_context(|| format!("Resolve the retained report at {}", directory.display()))?;
    let bytes = host::read_bounded(&directory.join("report.json"), MAX_REPORT)
        .context("Read the retained report")?;
    let retained: RetainedReport =
        serde_json::from_slice(&bytes).context("Parse the retained report")?;
    anyhow::ensure!(
        retained.schema == 1,
        "The retained report uses another schema"
    );
    anyhow::ensure!(
        !retained.cases.is_empty(),
        "The retained report has no case"
    );
    host::write_bytes(session, "replay/retained-report.json", &bytes)?;
    let mut subjects = Vec::new();
    for record in retained.cases {
        let case_bytes = retained_file(&directory, &record.case)?;
        let source_bytes = retained_file(&directory, &record.source)?;
        let case: Case = serde_json::from_slice(&case_bytes).context("Parse a retained case")?;
        case.validate()?;
        let source = String::from_utf8(source_bytes).context("A retained source is not UTF-8")?;
        subjects.push(Subject {
            name: record.name.clone(),
            case,
            source,
            nonce: record.nonce,
            retained: Some(record),
        });
    }
    Ok(subjects)
}

fn retained_file(directory: &Path, artifact: &Artifact) -> Result<Vec<u8>> {
    super::safe_relative(Path::new(&artifact.path))?;
    let bytes = host::read_bounded(&directory.join(&artifact.path), MAX_REPORT)
        .with_context(|| format!("Read the retained file {}", artifact.path))?;
    if host::sha256(&bytes) != artifact.sha256 || bytes.len() as u64 != artifact.bytes {
        bail!(host::IdentityMismatch(format!(
            "The retained file {} changed after its report.",
            artifact.path
        )));
    }
    Ok(bytes)
}

/// Emit one case as a single-file Relax test whose last input pair is the run's nonce.
pub(crate) fn relax_source(case: &Case, nonce: [u64; 2]) -> Result<String> {
    if case.buffers.is_some() {
        bail!(host::UnsupportedHost(
            "The Relax lane does not support buffer cases.".into()
        ));
    }
    if case.contract.is_some() {
        bail!(host::UnsupportedHost(
            "The Relax lane does not support case contracts.".into()
        ));
    }
    let mut source = String::from("// compiler-lab Relax scalar case.\n");
    source.push_str(&case.to_rust_probe("generated"));
    source.push_str(
        "\n// `std::relax` exists only in the standard library that Relax compiles.\n\
         #[cfg(relax)]\nfn backend() -> String {\n    format!(\"relax domain={}\", std::relax::domain())\n}\n\n\
         #[cfg(not(relax))]\nfn backend() -> String {\n    \"native\".to_owned()\n}\n\n",
    );
    writeln!(source, "#[test]\nfn {TEST}() {{").expect("A string write cannot fail");
    writeln!(source, "    println!(\"{PREFIX}backend={{}}\", backend());")
        .expect("A string write cannot fail");
    writeln!(
        source,
        "    println!(\"{PREFIX}nonce={}:{}\");",
        nonce[0], nonce[1]
    )
    .expect("A string write cannot fail");
    source.push_str("    let inputs: &[[u64; 2]] = &[\n");
    for [a, b] in case.inputs.iter().chain(std::iter::once(&nonce)) {
        writeln!(source, "        [{a}u64, {b}u64],").expect("A string write cannot fail");
    }
    source.push_str("    ];\n    for &[a, b] in inputs {\n");
    writeln!(
        source,
        "        println!(\"{PREFIX}value={{}}\", generated(std::hint::black_box(a), std::hint::black_box(b)));"
    )
    .expect("A string write cannot fail");
    writeln!(
        source,
        "    }}\n    println!(\"{PREFIX}end={{}}\", inputs.len());\n}}"
    )
    .expect("A string write cannot fail");
    Ok(source)
}

/// The evaluator's outputs for the case inputs and then the nonce.
fn expected(case: &Case, nonce: [u64; 2]) -> Vec<u64> {
    let mut values = case.expected();
    values.push(crate::evaluator::evaluate(
        &case.steps,
        case.observation(),
        nonce[0],
        nonce[1],
    ));
    values
}

fn compare_case(
    session: &mut Session,
    identity: &Identity,
    toolchain: &Toolchain,
    profiles: &[Profile],
    subject: Subject,
) -> Result<CaseRecord> {
    let name = subject.name.clone();
    let case_artifact = host::write_bytes(
        session,
        &format!("cases/{name}.json"),
        &serde_json::to_vec_pretty(&subject.case)?,
    )?;
    let source = host::write_bytes(
        session,
        &format!("source/{name}.rs"),
        subject.source.as_bytes(),
    )?;
    let expected = expected(&subject.case, subject.nonce);
    session.write(&format!("cases/{name}-expected.json"), &expected)?;
    let reference = reference_execution(session, toolchain, &name, &source, &expected)?;
    let mut record = CaseRecord {
        name: name.clone(),
        seed: subject.case.seed,
        case: case_artifact,
        source: source.clone(),
        nonce: subject.nonce,
        expected: expected.clone(),
        reference,
        relax: Vec::new(),
        outcome: CaseOutcome::Pass,
        reduction: None,
        retained: Vec::new(),
    };
    let retained = subject.retained;
    let runs: Vec<Profile> = match &retained {
        Some(retained) => retained
            .relax
            .iter()
            .filter_map(|run| run.profile)
            .collect(),
        None => profiles.to_vec(),
    };
    for profile in runs {
        let configuration = Configuration::new(profile, Admission::Default);
        let label = format!("{name}-{}", profile.label());
        let mut execution = relax_execution(
            session,
            &identity.executable,
            identity,
            &configuration,
            &label,
            &source,
            &expected,
            subject.nonce,
        )?;
        execution.agrees_with_reference = Some(
            record.reference.outcome == CaseOutcome::Pass
                && execution.outcome == CaseOutcome::Pass
                && execution.outputs == record.reference.outputs,
        );
        if let Some(retained) = &retained {
            record.retained.push(relate(retained, profile, &execution));
        }
        record.relax.push(execution);
    }
    record.outcome = if record.reference.outcome != CaseOutcome::Pass {
        CaseOutcome::ReferenceFailure
    } else {
        record
            .relax
            .iter()
            .map(|execution| execution.outcome)
            .find(|outcome| *outcome != CaseOutcome::Pass)
            .unwrap_or(CaseOutcome::Pass)
    };
    if record.outcome != CaseOutcome::Pass {
        record.reduction = Some(Reduction {
            status: "unsupported".into(),
            detail: "The Relax lane has no reducer. The bundle keeps the complete retained subject, its evaluator values, and its rustc reference.".into(),
        });
    }
    session.write(&format!("cases/{name}-record.json"), &record)?;
    Ok(record)
}

/// Relate a new execution to the retained one with the same profile.
fn relate(retained: &CaseRecord, profile: Profile, execution: &Execution) -> RetainedEvidence {
    let Some(old) = retained
        .relax
        .iter()
        .find(|run| run.profile == Some(profile))
    else {
        return RetainedEvidence {
            profile: Some(profile),
            evidence_sha256: None,
            relation: "stale".into(),
            detail: "The retained report has no execution for this profile.".into(),
        };
    };
    let decision = match (&old.evidence_key, &execution.evidence_key) {
        (Some(old_key), Some(new_key)) => reuse(old_key, new_key),
        _ => Err("evidence"),
    };
    match decision {
        Err(part) => RetainedEvidence {
            profile: Some(profile),
            evidence_sha256: old.evidence_sha256.clone(),
            relation: "stale".into(),
            detail: format!("The retained evidence names another {part}; the new execution stands alone."),
        },
        Ok(()) if old.outcome == execution.outcome && old.outputs == execution.outputs => {
            RetainedEvidence {
                profile: Some(profile),
                evidence_sha256: old.evidence_sha256.clone(),
                relation: "reproduced".into(),
                detail: "The same subject, tools, target, and configuration produced the same outcome and outputs.".into(),
            }
        }
        Ok(()) => RetainedEvidence {
            profile: Some(profile),
            evidence_sha256: old.evidence_sha256.clone(),
            relation: "diverged".into(),
            detail: format!(
                "The retained outcome was {:?}, and the new outcome is {:?}.",
                old.outcome, execution.outcome
            ),
        },
    }
}

/// Compile the exact source with the direct rustc reference and run its test.
fn reference_execution(
    session: &mut Session,
    toolchain: &Toolchain,
    name: &str,
    source: &Artifact,
    expected: &[u64],
) -> Result<Execution> {
    let mut execution = Execution::new("rustc");
    let binary = session.root.join(format!("reference/{name}"));
    fs::create_dir_all(
        binary
            .parent()
            .context("The reference path has no parent")?,
    )?;
    let mut compile = toolchain.rustc_command();
    compile
        .args(["--edition", "2021", "--test", "-Copt-level=0", "-o"])
        .arg(&binary)
        .arg(session.root.join(&source.path));
    let label = format!("{name}-rustc-compile");
    let output = session.run(&label, &mut compile)?;
    execution.command = Some(label);
    if !process_passed(&output) {
        execution.outcome = match output.status {
            ProcessStatus::Timeout => CaseOutcome::Timeout,
            ProcessStatus::StorageLimit => CaseOutcome::StorageLimit,
            _ => CaseOutcome::Rejected,
        };
        execution.detail = format!(
            "rustc refused the source with {:?}.",
            host::parse_test("", &output.stderr, PREFIX).error_codes
        );
        return Ok(execution);
    }
    let mut run = Command::new(&binary);
    run.env_clear()
        .args(["--nocapture", "--test-threads=1", "--exact", TEST]);
    let label = format!("{name}-rustc-run");
    let output = session.run(&label, &mut run)?;
    execution.command = Some(label);
    execution.exit_code = output.exit_code;
    execution.elapsed_ms = Some(output.elapsed_ms);
    let program = host::libtest_lines(&output.stdout, PREFIX);
    let (outcome, detail, backend, outputs) = match output.status {
        ProcessStatus::Timeout => (CaseOutcome::Timeout, String::new(), None, Vec::new()),
        ProcessStatus::StorageLimit => (CaseOutcome::StorageLimit, String::new(), None, Vec::new()),
        _ if !process_passed(&output) => (
            CaseOutcome::ExecutionFailure,
            "The rustc test binary failed.".into(),
            None,
            Vec::new(),
        ),
        _ => match program_values(&program) {
            Err(detail) => (CaseOutcome::MalformedOutput, detail, None, Vec::new()),
            Ok((backend, _, values)) if values == expected => {
                (CaseOutcome::Pass, String::new(), Some(backend), values)
            }
            Ok((backend, _, values)) => (
                CaseOutcome::ReferenceFailure,
                mismatch_detail(expected, &values),
                Some(backend),
                values,
            ),
        },
    };
    execution.outcome = outcome;
    execution.detail = detail;
    execution.backend = backend;
    execution.outputs = outputs;
    Ok(execution)
}

/// Run the source under `program` with Relax's test driver and classify the result.
///
/// Controls pass a substitute `program` while keeping the verified identity record.
#[allow(clippy::too_many_arguments)]
fn relax_execution(
    session: &mut Session,
    program: &Path,
    identity: &Identity,
    configuration: &Configuration,
    label: &str,
    source: &Artifact,
    expected: &[u64],
    nonce: [u64; 2],
) -> Result<Execution> {
    let mut execution = Execution::new("relax");
    execution.profile = Some(configuration.profile);
    execution.configuration = Some(configuration.clone());
    execution.requested_tier = Some(configuration.profile.requested().to_owned());
    let work = session.root.join(format!("work/{label}"));
    fs::create_dir_all(&work)?;
    let mut command = host::command(program, identity, configuration, &work)?;
    command.arg("test").arg(session.root.join(&source.path));
    let output = session.run(label, &mut command)?;
    execution.command = Some(label.to_owned());
    execution.exit_code = output.exit_code;
    execution.elapsed_ms = Some(output.elapsed_ms);
    let key = EvidenceKey::new(&source.sha256, identity, configuration);
    execution.evidence_sha256 = Some(key.sha256());
    execution.evidence_key = Some(key);
    let test = host::parse_test(&output.stdout, &output.stderr, PREFIX);
    let (outcome, detail, backend, outputs, verified) = classify(
        &output,
        &test,
        expected,
        &format!("{}:{}", nonce[0], nonce[1]),
    );
    execution.observed_tier = Some(observed_tier(&test, outcome));
    execution.outcome = outcome;
    execution.detail = detail;
    execution.backend = backend;
    execution.outputs = outputs;
    execution.backend_verified = verified;
    execution.test = Some(test);
    Ok(execution)
}

fn observed_tier(test: &TestRun, outcome: CaseOutcome) -> ObservedTier {
    let summary = test.summary.as_ref();
    let (state, detail) = if outcome == CaseOutcome::Unsupported {
        (
            "unsupported",
            "The host refused the requested tier on this platform.",
        )
    } else {
        (
            "unobserved",
            "The pinned driver reports compile totals but no per-function tier, so the run claims no tier.",
        )
    };
    ObservedTier {
        state: state.into(),
        detail: detail.into(),
        compiled_functions: summary.and_then(|summary| summary.compiled_functions),
        code_bytes: summary.and_then(|summary| summary.code_bytes),
        rir_instructions: summary.and_then(|summary| summary.rir_instructions),
    }
}

type Classified = (CaseOutcome, String, Option<String>, Vec<u64>, bool);

/// Classify one Relax test run. Only a run with complete Relax evidence can pass or fail on values.
pub(crate) fn classify(
    output: &ProcessOutput,
    test: &TestRun,
    expected: &[u64],
    nonce: &str,
) -> Classified {
    let stop = |outcome, detail: &str| (outcome, detail.to_owned(), None, Vec::new(), false);
    match output.status {
        ProcessStatus::Timeout => {
            return stop(CaseOutcome::Timeout, "The Relax host reached its deadline.");
        }
        ProcessStatus::StorageLimit => {
            return stop(
                CaseOutcome::StorageLimit,
                "The run reached its storage limit.",
            );
        }
        _ => {}
    }
    if let Some(message) = host::unsupported_profile(output) {
        return stop(CaseOutcome::Unsupported, &message);
    }
    if test.rejected {
        return stop(
            CaseOutcome::Rejected,
            &format!("Relax refused the source with {:?}.", test.error_codes),
        );
    }
    let Some(summary) = &test.summary else {
        if process_passed(output) {
            return stop(
                CaseOutcome::Unverified,
                "The program ended successfully without a Relax test verdict, so no Relax evidence exists.",
            );
        }
        let detail = match &test.host_panic {
            Some(panic) => format!("The Relax host panicked: {panic}"),
            None => "The Relax host ended without a test verdict.".to_owned(),
        };
        return stop(CaseOutcome::CompilerFailure, &detail);
    };
    let ran = test
        .tests
        .iter()
        .find(|line| line.name.ends_with(&format!("::{TEST}")));
    if summary.failed > 0 || ran.is_some_and(|line| !line.passed) {
        return stop(
            CaseOutcome::ExecutionFailure,
            "The case test failed under Relax.",
        );
    }
    let (backend, echoed, values) = match program_values(&test.program) {
        Ok(parsed) => parsed,
        Err(detail) => return stop(CaseOutcome::MalformedOutput, &detail),
    };
    let fresh = echoed == nonce;
    let verified = backend.starts_with("relax domain=")
        && summary.passed == 1
        && summary.compiled_functions.is_some_and(|count| count > 0)
        && ran.is_some_and(|line| line.passed)
        && process_passed(output);
    if !verified || !fresh {
        let detail = if verified {
            format!(
                "The program echoed nonce {echoed}, not this run's {nonce}, so this source did not run."
            )
        } else {
            format!(
                "The run lacks Relax execution evidence: backend {backend:?}, summary {}, test line {}.",
                summary.compiled_functions.is_some(),
                ran.is_some()
            )
        };
        return (
            CaseOutcome::Unverified,
            detail,
            Some(backend),
            values,
            false,
        );
    }
    if values == expected {
        (
            CaseOutcome::Pass,
            String::new(),
            Some(backend),
            values,
            true,
        )
    } else {
        (
            CaseOutcome::WrongResult,
            mismatch_detail(expected, &values),
            Some(backend),
            values,
            true,
        )
    }
}

/// Parse the `backend=`, `nonce=` and `value=` lines and the closing `end=<count>` strictly.
pub(crate) fn program_values(lines: &[String]) -> Result<(String, String, Vec<u64>), String> {
    let mut lines = lines.iter();
    let backend = lines
        .next()
        .and_then(|line| line.strip_prefix("backend="))
        .ok_or_else(|| "The program output does not begin with its backend line.".to_owned())?
        .to_owned();
    let nonce = lines
        .next()
        .and_then(|line| line.strip_prefix("nonce="))
        .ok_or_else(|| "The program output lacks its nonce line.".to_owned())?
        .to_owned();
    let mut values = Vec::new();
    for line in lines.by_ref() {
        if let Some(value) = line.strip_prefix("value=") {
            values.push(
                value
                    .parse::<u64>()
                    .map_err(|_| format!("The output line {line:?} holds no 64-bit word."))?,
            );
        } else if let Some(count) = line.strip_prefix("end=") {
            let count: usize = count
                .parse()
                .map_err(|_| format!("The closing line {line:?} holds no count."))?;
            if count != values.len() {
                return Err(format!(
                    "The program reports {count} values and printed {}.",
                    values.len()
                ));
            }
            if let Some(extra) = lines.next() {
                return Err(format!("The output continues after its end: {extra:?}."));
            }
            return Ok((backend, nonce, values));
        } else {
            return Err(format!("The output line {line:?} is not a case value."));
        }
    }
    Err("The program output has no closing line.".into())
}

fn mismatch_detail(expected: &[u64], values: &[u64]) -> String {
    if expected.len() != values.len() {
        return format!(
            "Expected {} values and observed {}.",
            expected.len(),
            values.len()
        );
    }
    let index = expected
        .iter()
        .zip(values)
        .position(|(left, right)| left != right)
        .unwrap_or(0);
    format!(
        "Output {index} is {} and the evaluator expects {}.",
        values[index], expected[index]
    )
}

/// Probe each known profile once; a profile counts as supported only after a passing probe.
fn probe_profiles(
    session: &mut Session,
    identity: &Identity,
    selected: &[Profile],
) -> Result<Vec<ProfileRecord>> {
    let case = generate(0, 3);
    let nonce = [host::random_word(), host::random_word()];
    let source = host::write_bytes(
        session,
        "profiles/probe.rs",
        relax_source(&case, nonce)?.as_bytes(),
    )?;
    let expected = expected(&case, nonce);
    let mut records = Vec::new();
    for profile in [Profile::Default, Profile::O3Off, Profile::Interpreter] {
        let configuration = Configuration::new(profile, Admission::Default);
        let label = format!("profile-{}", profile.label());
        let execution = relax_execution(
            session,
            &identity.executable,
            identity,
            &configuration,
            &label,
            &source,
            &expected,
            nonce,
        )?;
        let support = match execution.outcome {
            CaseOutcome::Pass => "supported",
            CaseOutcome::Unsupported => "unsupported",
            _ => "unverified",
        };
        records.push(ProfileRecord {
            profile,
            requested: profile.requested(),
            environment: configuration
                .environment
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            selected: selected.contains(&profile),
            support: support.into(),
            detail: if execution.detail.is_empty() {
                format!("The probe command {label} passed.")
            } else {
                execution.detail
            },
        });
    }
    Ok(records)
}

fn control(
    name: &'static str,
    purpose: &'static str,
    expected: CaseOutcome,
    observed: CaseOutcome,
    detail: String,
) -> Control {
    Control {
        name,
        purpose,
        expected,
        observed,
        passed: expected == observed,
        detail,
    }
}

/// Deliberate failures that must keep their separate outcomes.
fn controls(
    session: &mut Session,
    identity: &Identity,
    toolchain: &Toolchain,
    cases: &[CaseRecord],
) -> Result<Vec<Control>> {
    let mut controls = Vec::new();
    let configuration = Configuration::new(Profile::Default, Admission::Default);
    let absent = session
        .root
        .join("controls/absent-host/bin/compiler-lab-relax-host");
    let observed = match host::resolve(session, &absent) {
        Ok(_) => CaseOutcome::Pass,
        Err(error) => match host::error_outcome(&error) {
            Outcome::Unavailable => CaseOutcome::Unavailable,
            _ => CaseOutcome::CompilerFailure,
        },
    };
    controls.push(control(
        "missing-tool",
        "An absent host executable reports unavailable before any run.",
        CaseOutcome::Unavailable,
        observed,
        absent.display().to_string(),
    ));
    let case = generate(7, 12);
    let nonce = [host::random_word(), host::random_word()];
    let source_text = relax_source(&case, nonce)?;
    let expected_values = expected(&case, nonce);
    // A native fallback: the substitute answers the pinned version but runs the rustc build.
    let source = host::write_bytes(session, "controls/native/case.rs", source_text.as_bytes())?;
    let reference = reference_execution(
        session,
        toolchain,
        "control-native",
        &source,
        &expected_values,
    )?;
    let substitute = native_substitute(session, identity)?;
    let execution = relax_execution(
        session,
        &substitute,
        identity,
        &configuration,
        "control-native-substitution",
        &source,
        &expected_values,
        nonce,
    )?;
    controls.push(control(
        "native-substitution",
        "A substitute that reports the pinned version but runs a native build cannot satisfy Relax evidence.",
        CaseOutcome::Unverified,
        execution.outcome,
        format!(
            "Reference {:?}; substitute {}",
            reference.outcome, execution.detail
        ),
    ));
    let wrong = source_text.replacen("y.rotate_left(17)", "y.rotate_left(18)", 1);
    anyhow::ensure!(
        wrong != source_text,
        "The wrong-result control did not change the source"
    );
    let source = host::write_bytes(session, "controls/wrong-result/case.rs", wrong.as_bytes())?;
    let execution = relax_execution(
        session,
        &identity.executable,
        identity,
        &configuration,
        "control-wrong-result",
        &source,
        &expected_values,
        nonce,
    )?;
    controls.push(control(
        "wrong-result",
        "A deliberately wrong emission disagrees with the evaluator.",
        CaseOutcome::WrongResult,
        execution.outcome,
        execution.detail,
    ));
    let rejected = source_text.replacen(
        &format!("fn {TEST}() {{\n"),
        &format!("fn {TEST}() {{\n    let _rejected: u32 = 1u64;\n"),
        1,
    );
    let source = host::write_bytes(
        session,
        "controls/failed-check/case.rs",
        rejected.as_bytes(),
    )?;
    let execution = relax_execution(
        session,
        &identity.executable,
        identity,
        &configuration,
        "control-failed-check",
        &source,
        &expected_values,
        nonce,
    )?;
    let reference = reference_execution(
        session,
        toolchain,
        "control-failed-check",
        &source,
        &expected_values,
    )?;
    let codes = execution
        .test
        .as_ref()
        .map(|test| test.error_codes.clone())
        .unwrap_or_default();
    let observed = if execution.outcome == CaseOutcome::Rejected
        && codes.iter().any(|code| code == "E0308")
        && reference.outcome == CaseOutcome::Rejected
    {
        CaseOutcome::Rejected
    } else {
        execution.outcome
    };
    controls.push(control(
        "failed-check",
        "A type error is a rejection for the intended reason (E0308) in Relax and in rustc.",
        CaseOutcome::Rejected,
        observed,
        format!("Relax {codes:?}; rustc {}", reference.detail),
    ));
    let endless = source_text.replacen(
        &format!("fn {TEST}() {{\n"),
        &format!("fn {TEST}() {{\n    loop {{ std::hint::spin_loop(); }}\n"),
        1,
    );
    let source = host::write_bytes(session, "controls/timeout/case.rs", endless.as_bytes())?;
    let deadline = session.timeout;
    session.timeout = CONTROL_TIMEOUT;
    let execution = relax_execution(
        session,
        &identity.executable,
        identity,
        &configuration,
        "control-timeout",
        &source,
        &expected_values,
        nonce,
    );
    session.timeout = deadline;
    let execution = execution?;
    controls.push(control(
        "timeout",
        "A case that never ends stops at its deadline as a timeout.",
        CaseOutcome::Timeout,
        execution.outcome,
        execution.detail,
    ));
    let malformed = source_text.replacen(
        &format!("    println!(\"{PREFIX}end={{}}\", inputs.len());"),
        &format!("    println!(\"{PREFIX}value=not-a-word\");\n    println!(\"{PREFIX}end={{}}\", inputs.len());"),
        1,
    );
    anyhow::ensure!(
        malformed != source_text,
        "The malformed-output control did not change the source"
    );
    let source = host::write_bytes(
        session,
        "controls/malformed-output/case.rs",
        malformed.as_bytes(),
    )?;
    let execution = relax_execution(
        session,
        &identity.executable,
        identity,
        &configuration,
        "control-malformed-output",
        &source,
        &expected_values,
        nonce,
    )?;
    controls.push(control(
        "malformed-output",
        "A program line that is not a 64-bit word is malformed output.",
        CaseOutcome::MalformedOutput,
        execution.outcome,
        execution.detail,
    ));
    controls.extend(stale_controls(cases));
    session.write("controls.json", &controls)?;
    Ok(controls)
}

/// One stale-evidence control: its name, the changed key part, and the change.
type Mutation = (&'static str, &'static str, fn(&mut EvidenceKey));

/// Mutate one part of a retained evidence key at a time; reuse must refuse each change.
fn stale_controls(cases: &[CaseRecord]) -> Vec<Control> {
    let retained = cases
        .iter()
        .flat_map(|case| case.relax.iter())
        .find_map(|execution| execution.evidence_key.clone());
    let Some(retained) = retained else {
        return vec![control(
            "stale-evidence",
            "Retained evidence with another identity cannot stand for a new run.",
            CaseOutcome::Stale,
            CaseOutcome::Unverified,
            "No retained execution key exists to mutate.".into(),
        )];
    };
    let mutations: [Mutation; 5] = [
        ("stale-source", "source", |key| key.source_sha256.push('0')),
        ("stale-std", "std", |key| key.std_tree_sha256.push('0')),
        ("stale-host", "host", |key| key.host_sha256.push('0')),
        ("stale-target", "target", |key| {
            key.target.push_str("-other")
        }),
        ("stale-configuration", "configuration", |key| {
            key.configuration = Configuration::new(Profile::O3Off, Admission::CheckFirst);
        }),
    ];
    mutations
        .into_iter()
        .map(|(name, part, mutate)| {
            let mut current = retained.clone();
            mutate(&mut current);
            let (observed, detail) = match reuse(&retained, &current) {
                Err(found) if found == part => (
                    CaseOutcome::Stale,
                    format!("Reuse names the changed {found}."),
                ),
                Err(found) => (
                    CaseOutcome::Unverified,
                    format!("Reuse names {found}, not {part}."),
                ),
                Ok(()) => (CaseOutcome::Pass, "Reuse accepted changed evidence.".into()),
            };
            control(
                name,
                "Retained evidence with one changed identity part cannot stand for a new run.",
                CaseOutcome::Stale,
                observed,
                detail,
            )
        })
        .collect()
}

/// Write the native-substitution control program: the pinned version banner and a rustc build.
fn native_substitute(session: &Session, identity: &Identity) -> Result<PathBuf> {
    let directory = session.root.join("controls/native");
    let binary = session.root.join("reference/control-native");
    let script = format!(
        "#!/bin/sh\n# A deliberate native fallback for the Relax evidence control.\n\
         if [ \"$1\" = --version ]; then echo '{}'; exit 0; fi\n\
         exec '{}' --nocapture --test-threads=1\n",
        identity.reported_version,
        binary.display()
    );
    let path = directory.join("substitute-host");
    host::write_bytes(
        session,
        "controls/native/substitute-host",
        script.as_bytes(),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{ProcessTermination, UnknownTermination};

    fn process(
        status: ProcessStatus,
        code: Option<i32>,
        stdout: &str,
        stderr: &str,
    ) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: ProcessTermination::unknown(UnknownTermination::Unavailable),
            status,
            exit_code: code,
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: stdout.into(),
            stderr: stderr.into(),
            elapsed_ms: 0,
        }
    }

    const NONCE: &str = "11:13";

    fn relax_stdout_with(backend: &str, nonce: &str, values: &[u64]) -> String {
        let mut text =
            format!("boot: x; 1 tests\n{PREFIX}backend={backend}\n{PREFIX}nonce={nonce}\n");
        for value in values {
            text.push_str(&format!("{PREFIX}value={value}\n"));
        }
        text.push_str(&format!(
            "{PREFIX}end={}\ntest test_crate::{TEST} ... ok (1.00 ms)\n\
             test result: 1 passed; 0 failed. compiled 9 fns (90 bytes, 30 RIR insts): typeck 1.00 ms, lower 1.00 ms, opt 1.00 ms, codegen 1.00 ms\n",
            values.len()
        ));
        text
    }

    fn relax_stdout(backend: &str, values: &[u64]) -> String {
        relax_stdout_with(backend, NONCE, values)
    }

    fn classified(stdout: &str, stderr: &str, code: i32, expected: &[u64]) -> CaseOutcome {
        let output = process(
            if code == 0 {
                ProcessStatus::Success
            } else {
                ProcessStatus::Failure
            },
            Some(code),
            stdout,
            stderr,
        );
        let test = host::parse_test(stdout, stderr, PREFIX);
        classify(&output, &test, expected, NONCE).0
    }

    #[test]
    fn complete_relax_evidence_passes_and_a_changed_value_is_a_wrong_result() {
        let expected = [1, 2, 3];
        assert_eq!(
            classified(&relax_stdout("relax domain=0", &expected), "", 0, &expected),
            CaseOutcome::Pass
        );
        assert_eq!(
            classified(
                &relax_stdout("relax domain=0", &[1, 9, 3]),
                "",
                0,
                &expected
            ),
            CaseOutcome::WrongResult
        );
    }

    #[test]
    fn a_native_program_or_a_stale_input_is_unverified() {
        let expected = [1, 2, 3];
        assert_eq!(
            classified(&relax_stdout("native", &expected), "", 0, &expected),
            CaseOutcome::Unverified
        );
        assert_eq!(
            classified(
                &relax_stdout_with("relax domain=0", "7:7", &expected),
                "",
                0,
                &expected
            ),
            CaseOutcome::Unverified
        );
        // A wrong value with this run's nonce is a wrong result, not missing evidence.
        assert_eq!(
            classified(
                &relax_stdout("relax domain=0", &[1, 2, 4]),
                "",
                0,
                &expected
            ),
            CaseOutcome::WrongResult
        );
        let native = "running 1 test\ncompiler-lab-relax backend=native\ncompiler-lab-relax value=1\n\
            compiler-lab-relax end=1\ntest compiler_lab_case ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored\n";
        assert_eq!(classified(native, "", 0, &[1]), CaseOutcome::Unverified);
    }

    #[test]
    fn separate_failures_keep_separate_outcomes() {
        assert_eq!(
            classified(
                "",
                "/w/a.rs:2:26: E0308: mismatched types\nerror: could not compile `a.rs` (test) due to 1 previous error: no test ran\n",
                101,
                &[1]
            ),
            CaseOutcome::Rejected
        );
        assert_eq!(
            classified(
                "",
                "thread 'main' (1) panicked at /x/jit.rs:1:1:\nmakepad run: MAKEPAD_RUN_NO_CODEGEN is supported on arm64 Apple targets only\n",
                101,
                &[1]
            ),
            CaseOutcome::Unsupported
        );
        assert_eq!(classified("", "", 139, &[1]), CaseOutcome::CompilerFailure);
        let failed = format!(
            "{PREFIX}backend=relax domain=0\n{PREFIX}nonce={NONCE}\ntest test_crate::{TEST} ... FAILED (1.00 ms)\n  report: {{\"kind\":\"panic\"}}\n\
             test result: 0 passed; 1 failed. compiled 9 fns (90 bytes, 30 RIR insts): typeck 1.00 ms\n"
        );
        assert_eq!(
            classified(&failed, "", 1, &[1]),
            CaseOutcome::ExecutionFailure
        );
        let malformed = relax_stdout("relax domain=0", &[1]).replace("value=1", "value=x");
        assert_eq!(
            classified(&malformed, "", 0, &[1]),
            CaseOutcome::MalformedOutput
        );
        let timeout = process(ProcessStatus::Timeout, None, "", "");
        let test = host::parse_test("", "", PREFIX);
        assert_eq!(
            classify(&timeout, &test, &[1], NONCE).0,
            CaseOutcome::Timeout
        );
    }

    #[test]
    fn program_values_are_strict() {
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            program_values(&lines("backend=relax domain=0\nnonce=1:2\nvalue=4\nend=1")).unwrap(),
            ("relax domain=0".to_owned(), "1:2".to_owned(), vec![4])
        );
        assert!(program_values(&lines("nonce=1:2\nvalue=4\nend=1")).is_err());
        assert!(program_values(&lines("backend=x\nvalue=4\nend=1")).is_err());
        assert!(program_values(&lines("backend=x\nnonce=1:2\nvalue=4\nend=2")).is_err());
        assert!(program_values(&lines("backend=x\nnonce=1:2\nvalue=4")).is_err());
        assert!(program_values(&lines("backend=x\nnonce=1:2\nvalue=4\nend=1\nvalue=5")).is_err());
        assert!(
            program_values(&lines(
                "backend=x\nnonce=1:2\nvalue=18446744073709551616\nend=1"
            ))
            .is_err()
        );
    }

    #[test]
    fn libtest_output_keeps_the_first_program_line() {
        let stdout = "\nrunning 1 test\ntest compiler_lab_case ... compiler-lab-relax backend=native\n\
            compiler-lab-relax nonce=1:2\nok\n";
        assert_eq!(
            host::libtest_lines(stdout, PREFIX),
            ["backend=native", "nonce=1:2"]
        );
    }

    #[test]
    fn the_emitted_source_binds_the_nonce_and_names_the_backend() {
        let case = generate(3, 8);
        let source = relax_source(&case, [11, 13]).unwrap();
        assert!(source.contains("[11u64, 13u64],"));
        assert!(source.contains(&format!("println!(\"{PREFIX}nonce=11:13\");")));
        assert!(source.contains("#[cfg(relax)]"));
        assert!(source.contains("std::relax::domain()"));
        assert!(source.contains(&format!("fn {TEST}()")));
        let values = expected(&case, [11, 13]);
        assert_eq!(values.len(), case.inputs.len() + 1);
        assert_eq!(
            *values.last().unwrap(),
            crate::evaluator::evaluate(&case.steps, case.observation(), 11, 13)
        );
    }

    #[test]
    fn buffer_cases_are_unsupported_features() {
        let case = crate::case::generate_bounded_buffers(5, 12);
        if case.buffers.is_some() {
            let error = relax_source(&case, [1, 2]).unwrap_err();
            assert_eq!(host::error_outcome(&error), Outcome::Unsupported);
        }
    }

    fn key() -> EvidenceKey {
        EvidenceKey {
            source_sha256: "a".repeat(64),
            std_tree_sha256: "b".repeat(64),
            host_sha256: "c".repeat(64),
            relax_provenance: "makepad run x".into(),
            target: "x86_64-unknown-linux-gnu".into(),
            cpu_model: Some("cpu".into()),
            cpu_flags_sha256: Some("d".repeat(64)),
            configuration: Configuration::new(Profile::Default, Admission::Default),
        }
    }

    #[test]
    fn every_identity_part_invalidates_reuse() {
        let retained = key();
        assert_eq!(reuse(&retained, &retained), Ok(()));
        let mut changed = key();
        changed.relax_provenance.push('x');
        assert_eq!(reuse(&retained, &changed), Err("host"));
        let mut changed = key();
        changed.cpu_flags_sha256 = None;
        assert_eq!(reuse(&retained, &changed), Err("target"));
        let controls = stale_controls(&[CaseRecord {
            name: "c".into(),
            seed: 0,
            case: Artifact {
                path: "c".into(),
                bytes: 0,
                sha256: String::new(),
            },
            source: Artifact {
                path: "s".into(),
                bytes: 0,
                sha256: String::new(),
            },
            nonce: [0, 0],
            expected: Vec::new(),
            reference: Execution::new("rustc"),
            relax: vec![Execution {
                evidence_key: Some(retained),
                ..Execution::new("relax")
            }],
            outcome: CaseOutcome::Pass,
            reduction: None,
            retained: Vec::new(),
        }]);
        assert_eq!(controls.len(), 5);
        assert!(
            controls.iter().all(|control| control.passed),
            "{controls:?}"
        );
    }

    #[test]
    fn an_absent_retained_key_is_a_failed_stale_control() {
        let controls = stale_controls(&[]);
        assert_eq!(controls.len(), 1);
        assert!(!controls[0].passed);
    }
}

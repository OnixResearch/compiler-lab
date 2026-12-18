//! Check finite process protocols and observed event traces with native Rust.

pub mod child;
mod engine;
mod model;
mod scenarios;

use super::{CommonOptions, Outcome, Session, hash_file};
use crate::process::{ProcessEvent, ProcessStatus, ProcessTrace};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use model::Config;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_TRACE_BYTES: u64 = 64 * 1024;
const MAX_EVENTS: usize = 256;

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Add a saved schema 1 process trace to the built-in checks.
    #[arg(long)]
    pub trace: Vec<PathBuf>,
}

#[derive(Args, Debug)]
pub struct WorkerOptions {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, conflicts_with = "replay")]
    trace: Option<PathBuf>,
    #[arg(long)]
    replay: Option<PathBuf>,
}

pub fn run_worker(options: WorkerOptions) -> Result<bool> {
    engine::worker(options)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct RuntimeIdentity {
    manifest: Artifact,
}

#[derive(Debug, Serialize)]
pub(crate) struct RuntimeTraceCheck {
    pub outcome: Outcome,
    pub complete: bool,
    events: usize,
    failed_event: Option<usize>,
    violation: Option<String>,
    detail: Option<String>,
}

pub(crate) fn validate_runtime_trace(trace: &ProcessTrace) -> Result<RuntimeTraceCheck> {
    ensure!(
        trace.schema == 1,
        "The process trace schema is not supported"
    );
    ensure!(
        trace.events.len() <= MAX_EVENTS,
        "The process trace exceeds the event limit"
    );
    let check = engine::check_trace(
        Config {
            capture_stdout: trace.stdout_captured,
            budget_enabled: trace.budget_enabled,
            repeat_termination: false,
        },
        trace,
    );
    Ok(RuntimeTraceCheck {
        outcome: check.outcome,
        complete: check.temporal_checked,
        events: trace.events.len(),
        failed_event: check.failed_event,
        violation: check.violation,
        detail: check.detail,
    })
}

pub(crate) fn runtime_identity(session: &Session) -> Result<RuntimeIdentity> {
    let mut sources = Vec::new();
    for (name, bytes) in [
        ("model.rs", include_bytes!("model.rs").as_slice()),
        ("engine.rs", include_bytes!("engine.rs").as_slice()),
        ("lifecycle.rs", include_bytes!("mod.rs").as_slice()),
        ("process.rs", include_bytes!("../../process.rs").as_slice()),
        ("storage.rs", include_bytes!("../../storage.rs").as_slice()),
        ("validation.rs", include_bytes!("../mod.rs").as_slice()),
        (
            "Cargo.lock",
            include_bytes!("../../../Cargo.lock").as_slice(),
        ),
    ] {
        sources.push(write_bytes(
            session,
            &format!("lifecycle/sources/{name}"),
            bytes,
        )?);
    }
    session.write(
        "lifecycle/checker.json",
        &serde_json::json!({
            "schema": 1,
            "kind": "runtime_trace_checker",
            "checker": checker_identity()?,
            "scope": "Finite lifecycle conformance for captured Session commands. This is not an exhaustive check of native execution.",
            "assumptions": [
                "Recorded events match actual process operations.",
                "OS operations return without errors. Incomplete error traces cannot pass.",
                "Signal delivery, detached descendants, and arbitrary schedules remain outside the model.",
                "The Rust compiler, host OS, artifact capture, and reused semantics remain trusted.",
            ],
            "executable": artifact(&std::env::current_exe()?.canonicalize()?)?,
            "sources": sources,
        }),
    )?;
    Ok(RuntimeIdentity {
        manifest: artifact(&session.root.join("lifecycle/checker.json"))?,
    })
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Model,
    ModelControl,
    ModelReplay,
    Observed,
    TraceControl,
    Imported,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Expected {
    Accept,
    RepeatedTermination,
    InvalidTrace,
}

#[derive(Debug, Serialize)]
struct Case {
    name: String,
    kind: Kind,
    expected: Expected,
    matched: bool,
    inputs: Vec<Artifact>,
    trace: Option<Artifact>,
    parent_trace: Option<Artifact>,
    execution: Option<Artifact>,
    counterexample: Option<Artifact>,
    check: engine::Check,
}

#[derive(Debug, Serialize)]
struct CheckerIdentity {
    name: &'static str,
    version: String,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 6],
    checker: Option<CheckerIdentity>,
    executable: Option<Artifact>,
    compiled_sources: Vec<Artifact>,
    cases: Vec<Case>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    for path in &options.trace {
        if path.is_file() {
            continue;
        }
        ensure!(
            !path.exists(),
            "The lifecycle trace is not a file at {}",
            path.display()
        );
        bail!("The lifecycle trace is absent at {}", path.display());
    }
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 3,
        outcome: Outcome::Unverified,
        scope: "Finite Rust model checks and event conformance for sampled executions. No proof of all Rust executions or compiler correctness.",
        assumptions: [
            "An enabled lifecycle transition eventually occurs. A strict finite rank excludes nonterminal cycles.",
            "Modeled OS operations return without errors. Partial OS-error traces cannot pass.",
            "Process groups receive at most one termination request. Signal delivery and detached descendants remain outside this model.",
            "Time, output bytes, process identifiers, and concurrent filesystem changes remain abstract.",
            "The Rust compiler, Stateright, host OS, and recorded event observations remain trusted.",
            "Stateright identifies states through hash fingerprints. Hash collisions remain a checker assumption.",
        ],
        checker: None,
        executable: None,
        compiled_sources: Vec::new(),
        cases: Vec::new(),
        detail: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(super::sentence(format!("{error:#}")));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.check_storage()?;
    let mut traces = Vec::new();
    for (index, path) in options.trace.iter().enumerate() {
        let (trace, bytes) = read_trace(path)?;
        let original = write_bytes(session, &format!("imports/{index:04}.json"), &bytes)?;
        traces.push((trace, original));
    }
    report.executable = Some(artifact(&std::env::current_exe()?.canonicalize()?)?);
    for (relative, source) in [
        ("main.rs", include_str!("../../main.rs")),
        ("process.rs", include_str!("../../process.rs")),
        ("storage.rs", include_str!("../../storage.rs")),
        ("validation.rs", include_str!("../mod.rs")),
        ("lifecycle.rs", include_str!("mod.rs")),
        ("lifecycle-engine.rs", include_str!("engine.rs")),
        ("lifecycle-model.rs", include_str!("model.rs")),
        ("lifecycle-scenarios.rs", include_str!("scenarios.rs")),
        ("lifecycle-child.rs", include_str!("child.rs")),
        ("Cargo.toml", include_str!("../../../Cargo.toml")),
        ("Cargo.lock", include_str!("../../../Cargo.lock")),
        (
            "rust-toolchain.toml",
            include_str!("../../../rust-toolchain.toml"),
        ),
    ] {
        report.compiled_sources.push(write_text(
            session,
            &format!("compiled-sources/{relative}"),
            source,
        )?);
    }
    report.checker = Some(checker_identity()?);
    let model_source = report
        .compiled_sources
        .iter()
        .find(|source| source.path.ends_with("lifecycle-model.rs"))
        .context("The compiled lifecycle model is absent")?
        .clone();
    for (name, capture_stdout, budget_enabled) in [
        ("captured-budget", true, true),
        ("captured-no-budget", true, false),
        ("redirected-budget", false, true),
        ("redirected-no-budget", false, false),
    ] {
        let case = check_model(
            session,
            &model_source,
            name,
            Kind::Model,
            Expected::Accept,
            Config {
                capture_stdout,
                budget_enabled,
                repeat_termination: false,
            },
            None,
        )?;
        if !case.check.completed {
            report.outcome = case.check.outcome;
            report.detail = Some(stopped_detail(&case));
            report.cases.push(case);
            return Ok(());
        }
        report.cases.push(case);
    }
    report.cases.push(check_model(
        session,
        &model_source,
        "repeated-termination",
        Kind::ModelControl,
        Expected::RepeatedTermination,
        Config {
            capture_stdout: true,
            budget_enabled: true,
            repeat_termination: true,
        },
        None,
    )?);
    let broken = report.cases.last().context("The model control is absent")?;
    if !broken.matched {
        report.outcome = if matches!(broken.check.outcome, Outcome::Pass | Outcome::Fail) {
            Outcome::Fail
        } else {
            broken.check.outcome
        };
        report.detail =
            Some("The repeated-termination control did not produce its expected failure".into());
        return Ok(());
    }
    ensure!(
        fs::read_to_string(&broken.inputs[0].path)? == include_str!("model.rs"),
        "The saved lifecycle model changed"
    );
    let saved_config: Config = serde_json::from_slice(&fs::read(&broken.inputs[1].path)?)?;
    let saved_counterexample = broken
        .counterexample
        .as_ref()
        .context("The model counterexample is absent")?;
    let mut reproduction = check_model(
        session,
        &model_source,
        "repeated-termination-model-replay",
        Kind::ModelReplay,
        Expected::RepeatedTermination,
        saved_config,
        Some(saved_counterexample),
    )?;
    reproduction.matched &= reproduction.inputs[0].blake3 == broken.inputs[0].blake3
        && reproduction.inputs[1].blake3 == broken.inputs[1].blake3
        && reproduction.check.violation == broken.check.violation
        && reproduction
            .counterexample
            .as_ref()
            .map(|artifact| &artifact.blake3)
            == broken
                .counterexample
                .as_ref()
                .map(|artifact| &artifact.blake3);
    if !reproduction.check.completed {
        report.outcome = reproduction.check.outcome;
        report.detail = Some(stopped_detail(&reproduction));
        report.cases.push(reproduction);
        return Ok(());
    }
    report.cases.push(reproduction);

    let observations = scenarios::run(session)?;
    let mut captured_traces = Vec::with_capacity(observations.len());
    for observation in &observations {
        let expected = if observation.expected_error {
            Expected::InvalidTrace
        } else {
            Expected::Accept
        };
        let mut case = check_trace(
            session,
            &model_source,
            observation.name,
            if observation.expected_error {
                Kind::TraceControl
            } else {
                Kind::Observed
            },
            expected,
            &observation.trace,
            None,
        )?;
        case.execution = Some(observation.execution.clone());
        case.matched &= observation.passed;
        captured_traces.push((
            observation.name,
            case.trace.clone().context("The trace snapshot is absent")?,
        ));
        report.cases.push(case);
    }
    let source = |name: &str| -> Result<(&ProcessTrace, &Artifact)> {
        let observation = observations
            .iter()
            .find(|observation| observation.name == name)
            .context("The control source execution is absent")?;
        let artifact = &captured_traces
            .iter()
            .find(|(id, _)| *id == name)
            .context("The control source trace is absent")?
            .1;
        Ok((&observation.trace, artifact))
    };
    let (success, success_artifact) = source("normal-exit")?;
    let (timeout, timeout_artifact) = source("timeout-descendants")?;
    let (storage, storage_artifact) = source("late-storage")?;
    let (failure, failure_artifact) = source("nonzero-exit")?;
    let mut duplicate = timeout.clone();
    let index = duplicate
        .events
        .iter()
        .position(|event| matches!(event, ProcessEvent::TerminationRequested {}))
        .context("The timeout execution has no termination request")?;
    duplicate
        .events
        .insert(index + 1, ProcessEvent::TerminationRequested {});
    let mut unreaped = success.clone();
    unreaped
        .events
        .retain(|event| !matches!(event, ProcessEvent::Reaped { .. }));
    let mut incomplete = success.clone();
    incomplete.events.pop();
    let mut trailing = success.clone();
    trailing.events.push(ProcessEvent::TerminationRequested {});
    let mut storage_success = storage.clone();
    forge_success(&mut storage_success);
    let mut failure_success = failure.clone();
    forge_success(&mut failure_success);
    for (name, trace, parent) in [
        ("duplicate-termination", &duplicate, timeout_artifact),
        ("return-without-reap", &unreaped, success_artifact),
        ("incomplete-return", &incomplete, success_artifact),
        ("event-after-return", &trailing, success_artifact),
        ("success-over-storage", &storage_success, storage_artifact),
        ("success-over-failure", &failure_success, failure_artifact),
    ] {
        report.cases.push(check_trace(
            session,
            &model_source,
            name,
            Kind::TraceControl,
            Expected::InvalidTrace,
            trace,
            Some(parent.clone()),
        )?);
    }
    for (index, (trace, original)) in traces.into_iter().enumerate() {
        report.cases.push(check_trace(
            session,
            &model_source,
            &format!("imported-{index:04}"),
            Kind::Imported,
            Expected::Accept,
            &trace,
            Some(original),
        )?);
    }
    report.outcome = if report.cases.iter().all(|case| case.matched) {
        report.detail = Some(pass_detail(report.cases.len()));
        Outcome::Pass
    } else {
        let offender = report
            .cases
            .iter()
            .filter(|case| !case.matched)
            .find(|case| !matches!(case.check.outcome, Outcome::Pass | Outcome::Fail));
        if let Some(case) = offender {
            report.detail = Some(stopped_detail(case));
        }
        offender.map_or(Outcome::Fail, |case| case.check.outcome)
    };
    session.check_storage()
}

/// A stopped case names the case and its outcome.
fn stopped_detail(case: &Case) -> String {
    super::sentence(format!(
        "The {} case ended with {}",
        case.name,
        case.check.outcome.label()
    ))
}

/// Name the case count in a lifecycle pass.
fn pass_detail(cases: usize) -> String {
    if cases == 1 {
        "One lifecycle case matched its expected result, and each finite model check completed."
            .to_owned()
    } else {
        format!(
            "Every one of the {cases} lifecycle cases matched its expected result, and each finite model check completed."
        )
    }
}

fn forge_success(trace: &mut ProcessTrace) {
    for event in &mut trace.events {
        if let ProcessEvent::ResultSelected { status } | ProcessEvent::Returned { status } = event {
            *status = ProcessStatus::Success;
        }
    }
}

fn check_model(
    session: &mut Session,
    model_source: &Artifact,
    name: &str,
    kind: Kind,
    expected: Expected,
    config: Config,
    replay: Option<&Artifact>,
) -> Result<Case> {
    let directory = format!("cases/{name}");
    session.write(&format!("{directory}/config.json"), &config)?;
    let mut inputs = vec![
        model_source.clone(),
        artifact(&session.root.join(&directory).join("config.json"))?,
    ];
    if let Some(replay) = replay {
        inputs.push(replay.clone());
    }
    let check = engine::check(
        session,
        name,
        &session.root.join(&directory),
        None,
        replay.map(|saved| saved.path.as_path()),
    )?;
    let counterexample = if let Some(saved) = &check.counterexample {
        let path = format!("{directory}/counterexample.json");
        session.write(&path, saved)?;
        Some(artifact(&session.root.join(path))?)
    } else {
        None
    };
    Ok(Case {
        name: name.into(),
        kind,
        expected,
        matched: matches_expected(expected, &check),
        inputs,
        trace: None,
        parent_trace: None,
        execution: None,
        counterexample,
        check,
    })
}

fn check_trace(
    session: &mut Session,
    model_source: &Artifact,
    name: &str,
    kind: Kind,
    expected: Expected,
    trace: &ProcessTrace,
    parent_trace: Option<Artifact>,
) -> Result<Case> {
    ensure!(
        trace.schema == 1,
        "The process trace schema is not supported"
    );
    ensure!(
        trace.events.len() <= MAX_EVENTS,
        "The process trace exceeds the event limit"
    );
    let directory = format!("cases/{name}");
    let relative = format!("{directory}/trace.json");
    session.write(&relative, trace)?;
    let trace_artifact = artifact(&session.root.join(&relative))?;
    let config = Config {
        capture_stdout: trace.stdout_captured,
        budget_enabled: trace.budget_enabled,
        repeat_termination: false,
    };
    session.write(&format!("{directory}/config.json"), &config)?;
    let inputs = vec![
        model_source.clone(),
        artifact(&session.root.join(&directory).join("config.json"))?,
    ];
    let check = engine::check(
        session,
        name,
        &session.root.join(&directory),
        Some(&trace_artifact.path),
        None,
    )?;
    Ok(Case {
        name: name.into(),
        kind,
        expected,
        matched: matches_expected(expected, &check),
        inputs,
        trace: Some(trace_artifact),
        parent_trace,
        execution: None,
        counterexample: None,
        check,
    })
}

fn matches_expected(expected: Expected, check: &engine::Check) -> bool {
    match expected {
        Expected::Accept => {
            check.outcome == Outcome::Pass && check.completed && check.temporal_checked
        }
        Expected::RepeatedTermination => {
            check.outcome == Outcome::Fail
                && check.completed
                && check.violation.as_deref() == Some("AtMostOneSignal")
                && check.counterexample_states > 0
        }
        Expected::InvalidTrace => {
            check.outcome == Outcome::Fail
                && check.completed
                && check.violation.as_deref() == Some("TraceComplete")
                && check.counterexample_states > 0
        }
    }
}

fn read_trace(path: &Path) -> Result<(ProcessTrace, Vec<u8>)> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_TRACE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_TRACE_BYTES,
        "The trace input exceeds 64 KiB"
    );
    let trace: ProcessTrace = serde_json::from_slice(&bytes)
        .with_context(|| format!("Read process trace {}", path.display()))?;
    ensure!(
        trace.schema == 1,
        "The process trace schema is not supported"
    );
    ensure!(
        trace.events.len() <= MAX_EVENTS,
        "The process trace exceeds the event limit"
    );
    Ok((trace, bytes))
}

fn artifact(path: &Path) -> Result<Artifact> {
    Ok(Artifact {
        path: path.to_owned(),
        blake3: hash_file(path)?,
    })
}

fn write_text(session: &Session, relative: &str, text: &str) -> Result<Artifact> {
    write_bytes(session, relative, text.as_bytes())
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<Artifact> {
    super::safe_relative(Path::new(relative))?;
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The evidence file has no parent")?)?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    artifact(&path)
}

fn checker_identity() -> Result<CheckerIdentity> {
    let lock: toml::Value = toml::from_str(include_str!("../../../Cargo.lock"))?;
    let version = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .and_then(|packages| {
            packages.iter().find(|package| {
                package.get("name").and_then(toml::Value::as_str) == Some("stateright")
            })
        })
        .and_then(|package| package.get("version"))
        .and_then(toml::Value::as_str)
        .context("The compiled lock file has no Stateright identity")?;
    Ok(CheckerIdentity {
        name: "stateright",
        version: version.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::pass_detail;

    /// A lifecycle pass names its case count in either number.
    #[test]
    fn a_lifecycle_pass_names_its_case_count() {
        assert_eq!(
            pass_detail(1),
            "One lifecycle case matched its expected result, and each finite model check completed."
        );
        assert!(pass_detail(23).starts_with("Every one of the 23 lifecycle cases matched"));
    }
}

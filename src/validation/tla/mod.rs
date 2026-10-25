//! Check finite process protocols and observed Rust traces through native TLC.

mod engine;
mod scenarios;

use super::{CommonOptions, Outcome, Session, hash_file};
use crate::process::{ProcessEvent, ProcessStatus, ProcessTrace, StopCause};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const LIFECYCLE: &str = include_str!("models/ProcessLifecycle.tla");
const MODEL_CONFIG: &str = include_str!("models/ProcessLifecycle.cfg");
const BROKEN_CONFIG: &str = include_str!("models/RepeatedTermination.cfg");
const TRACE_MODEL: &str = include_str!("models/ProcessTrace.tla");
const MAX_TRACE_BYTES: u64 = 64 * 1024;
const MAX_EVENTS: usize = 256;

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Java binary. The shell supplies the pinned runtime by default.
    #[arg(long)]
    pub java: Option<PathBuf>,
    /// Native tla2tools JAR. The shell supplies its pinned path.
    #[arg(long)]
    pub tla2tools: Option<PathBuf>,
    /// Add a saved schema 1 process trace to the built-in checks.
    #[arg(long)]
    pub trace: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
struct Artifact {
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Model,
    ModelControl,
    Reproduction,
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
    check: engine::Check,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 5],
    tools: Option<engine::ToolEvidence>,
    executable: Option<Artifact>,
    compiled_sources: Vec<Artifact>,
    cases: Vec<Case>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        scope: "Finite TLA model checks and event conformance for sampled Rust executions. No proof of all Rust executions or compiler correctness.",
        assumptions: [
            "Weak fairness applies to enabled abstract lifecycle steps.",
            "Modeled OS operations return without errors. Partial OS-error traces cannot pass.",
            "Process groups receive at most one termination request. Signal delivery and detached descendants remain outside this model.",
            "Time, output bytes, process identifiers, and concurrent filesystem changes remain abstract.",
            "The Java runtime, native TLC, host OS, and recorded event observations remain trusted.",
        ],
        tools: None,
        executable: None,
        compiled_sources: Vec::new(),
        cases: Vec::new(),
        detail: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(format!("{error:#}"));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.check_storage()?;
    report.executable = Some(artifact(&std::env::current_exe()?.canonicalize()?)?);
    for (relative, source) in [
        ("process.rs", include_str!("../../process.rs")),
        ("storage.rs", include_str!("../../storage.rs")),
        ("validation.rs", include_str!("../mod.rs")),
        ("tla.rs", include_str!("mod.rs")),
        ("tla-engine.rs", include_str!("engine.rs")),
        ("tla-scenarios.rs", include_str!("scenarios.rs")),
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
    let tool = match engine::resolve(
        session,
        options.java.as_deref(),
        options.tla2tools.as_deref(),
    ) {
        Ok(tool) => tool,
        Err(error) => {
            report.outcome = match Outcome::from_error(&error) {
                Outcome::Timeout => Outcome::Timeout,
                Outcome::StorageLimit => Outcome::StorageLimit,
                _ => Outcome::Unavailable,
            };
            report.detail = Some(format!("{error:#}"));
            return Ok(());
        }
    };
    report.tools = Some(tool.evidence.clone());
    for (name, capture, budget) in [
        ("captured-budget", true, true),
        ("captured-no-budget", true, false),
        ("redirected-budget", false, true),
        ("redirected-no-budget", false, false),
    ] {
        let config = MODEL_CONFIG
            .replace(
                "CaptureStdout = TRUE",
                &format!("CaptureStdout = {}", boolean(capture)),
            )
            .replace(
                "BudgetEnabled = TRUE",
                &format!("BudgetEnabled = {}", boolean(budget)),
            );
        report.cases.push(check_model(
            session,
            &tool,
            name,
            Kind::Model,
            Expected::Accept,
            &config,
        )?);
    }
    report.cases.push(check_model(
        session,
        &tool,
        "repeated-termination",
        Kind::ModelControl,
        Expected::RepeatedTermination,
        BROKEN_CONFIG,
    )?);
    let broken = report.cases.last().context("The model control is absent")?;
    let saved_model = fs::read_to_string(&broken.inputs[0].path)?;
    let saved_config = fs::read_to_string(&broken.inputs[1].path)?;
    ensure!(
        saved_model == LIFECYCLE,
        "The saved lifecycle model changed"
    );
    let mut reproduction = check_model(
        session,
        &tool,
        "repeated-termination-reproduction",
        Kind::Reproduction,
        Expected::RepeatedTermination,
        &saved_config,
    )?;
    reproduction.matched &= reproduction.inputs[0].blake3 == broken.inputs[0].blake3
        && reproduction.inputs[1].blake3 == broken.inputs[1].blake3
        && reproduction.check.violation == broken.check.violation
        && reproduction.check.counterexample_states == broken.check.counterexample_states;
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
            &tool,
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
            &tool,
            name,
            Kind::TraceControl,
            Expected::InvalidTrace,
            trace,
            Some(parent.clone()),
        )?);
    }
    for (index, path) in options.trace.iter().enumerate() {
        let (trace, bytes) = read_trace(path)?;
        let original = write_bytes(session, &format!("imports/{index:04}.json"), &bytes)?;
        report.cases.push(check_trace(
            session,
            &tool,
            &format!("imported-{index:04}"),
            Kind::Imported,
            Expected::Accept,
            &trace,
            Some(original),
        )?);
    }
    report.outcome = if report.cases.iter().all(|case| case.matched) {
        Outcome::Pass
    } else {
        report
            .cases
            .iter()
            .filter(|case| !case.matched)
            .map(|case| case.check.outcome)
            .find(|outcome| !matches!(outcome, Outcome::Pass | Outcome::Fail))
            .unwrap_or(Outcome::Fail)
    };
    session.check_storage()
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
    tool: &engine::Tool,
    name: &str,
    kind: Kind,
    expected: Expected,
    config: &str,
) -> Result<Case> {
    let directory = format!("cases/{name}");
    let inputs = vec![
        write_text(
            session,
            &format!("{directory}/ProcessLifecycle.tla"),
            LIFECYCLE,
        )?,
        write_text(
            session,
            &format!("{directory}/ProcessLifecycle.cfg"),
            config,
        )?,
    ];
    let check = tool.check(
        session,
        name,
        &session.root.join(&directory),
        "ProcessLifecycle",
        "ProcessLifecycle.cfg",
    )?;
    Ok(Case {
        name: name.into(),
        kind,
        expected,
        matched: matches_expected(expected, &check),
        inputs,
        trace: None,
        parent_trace: None,
        execution: None,
        check,
    })
}

fn check_trace(
    session: &mut Session,
    tool: &engine::Tool,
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
    let inputs = vec![
        write_text(
            session,
            &format!("{directory}/ProcessLifecycle.tla"),
            LIFECYCLE,
        )?,
        write_text(
            session,
            &format!("{directory}/ProcessTrace.tla"),
            TRACE_MODEL,
        )?,
        write_text(
            session,
            &format!("{directory}/RecordedTrace.tla"),
            &trace_module(trace),
        )?,
        write_text(
            session,
            &format!("{directory}/RecordedTrace.cfg"),
            &trace_config(trace),
        )?,
    ];
    let check = tool.check(
        session,
        name,
        &session.root.join(&directory),
        "RecordedTrace",
        "RecordedTrace.cfg",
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
        check,
    })
}

fn matches_expected(expected: Expected, check: &engine::Check) -> bool {
    match expected {
        Expected::Accept => check.outcome == Outcome::Pass && check.temporal_checked,
        Expected::RepeatedTermination => {
            check.outcome == Outcome::Fail
                && check.completed
                && check.violation.as_deref() == Some("AtMostOneSignal")
                && check.counterexample_states > 0
        }
        Expected::InvalidTrace => {
            check.outcome == Outcome::Fail
                && check.completed
                && check.violation.as_deref() == Some("deadlock")
                && check.counterexample_states > 0
        }
    }
}

fn boolean(value: bool) -> &'static str {
    if value { "TRUE" } else { "FALSE" }
}

fn status_name(status: &ProcessStatus) -> &'static str {
    match status {
        ProcessStatus::Success => "success",
        ProcessStatus::Failure => "failure",
        ProcessStatus::Timeout => "timeout",
        ProcessStatus::StorageLimit => "storage_limit",
    }
}

fn trace_module(trace: &ProcessTrace) -> String {
    let mut text = String::from(
        "---- MODULE RecordedTrace ----\nEXTENDS ProcessTrace\n\nRecordedEvents == <<\n",
    );
    for (index, event) in trace.events.iter().enumerate() {
        let (kind, payload) = match event {
            ProcessEvent::PrecheckPassed {} => ("precheck_passed", ""),
            ProcessEvent::PrecheckBlocked {} => ("precheck_blocked", ""),
            ProcessEvent::Spawned {} => ("spawned", ""),
            ProcessEvent::StdoutClosed {} => ("stdout_closed", ""),
            ProcessEvent::StderrClosed {} => ("stderr_closed", ""),
            ProcessEvent::Reaped { success } => ("reaped", if *success { "true" } else { "false" }),
            ProcessEvent::StorageObserved {} => ("storage_observed", ""),
            ProcessEvent::Stop { cause } => (
                "stop",
                match cause {
                    StopCause::Timeout => "timeout",
                    StopCause::StorageLimit => "storage_limit",
                },
            ),
            ProcessEvent::TerminationRequested {} => ("termination_requested", ""),
            ProcessEvent::ExecutionFinished {} => ("execution_finished", ""),
            ProcessEvent::FinalStorageChecked { exceeded } => (
                "final_storage_checked",
                if *exceeded { "true" } else { "false" },
            ),
            ProcessEvent::ResultSelected { status } => ("result_selected", status_name(status)),
            ProcessEvent::CleanupFinished {} => ("cleanup_finished", ""),
            ProcessEvent::Returned { status } => ("returned", status_name(status)),
        };
        if index > 0 {
            text.push_str(",\n");
        }
        text.push_str(&format!(
            "    [kind |-> \"{kind}\", payload |-> \"{payload}\"]"
        ));
    }
    text.push_str("\n>>\n====\n");
    text
}

fn trace_config(trace: &ProcessTrace) -> String {
    format!(
        "SPECIFICATION TraceSpec\nCONSTANTS\n    CaptureStdout = {}\n    BudgetEnabled = {}\n    RepeatTermination = FALSE\n    TraceEvents <- RecordedEvents\nINVARIANTS\n    TypeOK\n    AtMostOneSignal\n    ReapedBeforeResult\n    StoragePrecedence\n    ResultMeaningful\nPROPERTY TraceComplete\n",
        boolean(trace.stdout_captured),
        boolean(trace.budget_enabled),
    )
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

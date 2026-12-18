//! Check a finite Rust repair-acceptance protocol and recorded verifier events.

pub(crate) mod admission;
mod engine;
mod model;

use super::{CommonOptions, Outcome, Session, hash_file};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use model::{Action, Config, Protocol};
use serde::{Deserialize, Serialize};
use stateright::{Expectation, Model};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) use model::Verdict;

const MAX_TRACE_BYTES: u64 = 64 * 1024;
const MAX_EVENTS: usize = 128;

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Add a recorded acceptance trace to the built-in protocol controls.
    #[arg(long)]
    pub trace: Vec<PathBuf>,
}

#[derive(Args, Debug)]
pub struct WorkerOptions {
    #[arg(long)]
    out: PathBuf,
    #[arg(long, conflicts_with = "trace")]
    unsafe_control: bool,
    #[arg(long)]
    trace: Option<PathBuf>,
}

pub fn run_worker(options: WorkerOptions) -> Result<bool> {
    engine::worker(options)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrozenBindings {
    pub original_source_blake3: String,
    pub contract_blake3: String,
    pub harness_blake3: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Subject {
    pub candidate_blake3: String,
    pub checked_source_blake3: String,
    pub checker_blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Event {
    FrozenClaims {
        matched: bool,
        bindings: FrozenBindings,
    },
    Executable {
        matched: bool,
    },
    SourceBound {
        subject: Subject,
    },
    Verus {
        verdict: Verdict,
        subject: Subject,
    },
    Lean {
        verdict: Verdict,
        subject: Subject,
    },
    Audit {
        verdict: Verdict,
        subject: Subject,
    },
    FinalIdentity {
        matched: bool,
        subject: Subject,
    },
    Abort {
        verdict: Verdict,
    },
    Accepted {},
    Rejected {},
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trace {
    pub schema: u32,
    pub task: String,
    pub frozen: Option<FrozenBindings>,
    pub subject: Option<Subject>,
    pub events: Vec<Event>,
}

impl Trace {
    pub(crate) fn new(task: &str) -> Self {
        Self {
            schema: 1,
            task: task.to_owned(),
            frozen: None,
            subject: None,
            events: Vec::with_capacity(9),
        }
    }

    fn action(&self, event: &Event) -> Action {
        let matches_subject = |subject: &Subject| self.subject.as_ref() == Some(subject);
        match event {
            Event::FrozenClaims { matched, bindings } => Action::FrozenClaims {
                matched: *matched && self.frozen.as_ref() == Some(bindings),
            },
            Event::Executable { matched } => Action::Executable { matched: *matched },
            Event::SourceBound { subject } => Action::SourceBound {
                matched: matches_subject(subject),
            },
            Event::Verus { verdict, subject } => Action::Verus {
                verdict: *verdict,
                identity_matches: matches_subject(subject),
            },
            Event::Lean { verdict, subject } => Action::Lean {
                verdict: *verdict,
                identity_matches: matches_subject(subject),
            },
            Event::Audit { verdict, subject } => Action::Audit {
                verdict: *verdict,
                identity_matches: matches_subject(subject),
            },
            Event::FinalIdentity { matched, subject } => Action::FinalIdentity {
                matched: *matched && matches_subject(subject),
            },
            Event::Abort { verdict } => Action::Abort { verdict: *verdict },
            Event::Accepted {} => Action::Accepted,
            Event::Rejected {} => Action::Rejected,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TraceCheck {
    pub valid: bool,
    pub complete: bool,
    pub accepted: bool,
    pub events: usize,
    pub failed_event: Option<usize>,
    pub violation: Option<String>,
    pub detail: Option<String>,
}

pub(crate) fn validate_trace(trace: &Trace) -> Result<TraceCheck> {
    ensure!(
        trace.schema == 1,
        "The acceptance trace schema is not supported"
    );
    ensure!(!trace.task.is_empty(), "The acceptance trace task is empty");
    ensure!(
        trace.events.len() <= MAX_EVENTS,
        "The acceptance trace exceeds the event limit"
    );
    if let Some(frozen) = &trace.frozen {
        valid_hash(&frozen.original_source_blake3)?;
        valid_hash(&frozen.contract_blake3)?;
        if let Some(harness) = &frozen.harness_blake3 {
            valid_hash(harness)?;
        }
    }
    if let Some(subject) = &trace.subject {
        valid_subject(subject)?;
    }
    let protocol = Protocol::new(Config {
        allow_unsafe_acceptance: false,
    });
    let properties = protocol.properties();
    let mut state = protocol.initial();
    let mut check = TraceCheck {
        valid: false,
        complete: false,
        accepted: false,
        events: trace.events.len(),
        failed_event: None,
        violation: None,
        detail: None,
    };
    for (index, event) in trace.events.iter().enumerate() {
        match event {
            Event::FrozenClaims { bindings, .. } => {
                valid_hash(&bindings.original_source_blake3)?;
                valid_hash(&bindings.contract_blake3)?;
                if let Some(harness) = &bindings.harness_blake3 {
                    valid_hash(harness)?;
                }
            }
            Event::SourceBound { subject }
            | Event::Verus { subject, .. }
            | Event::Lean { subject, .. }
            | Event::Audit { subject, .. }
            | Event::FinalIdentity { subject, .. } => valid_subject(subject)?,
            _ => {}
        }
        let Some(next) = protocol.step(&state, trace.action(event)) else {
            check.failed_event = Some(index);
            check.violation = Some("AllowedTransition".into());
            check.detail = Some("The event is not an allowed acceptance transition".into());
            return Ok(check);
        };
        state = next;
        for property in &properties {
            if matches!(property.expectation, Expectation::Always)
                && !(property.condition)(&protocol, &state)
            {
                check.failed_event = Some(index);
                check.violation = Some(property.name.into());
                return Ok(check);
            }
        }
    }
    check.complete = state.complete();
    check.accepted = state.accepted();
    check.valid = check.complete;
    if !check.complete {
        check.violation = Some("EventuallyDecides".into());
        check.detail = Some("The acceptance trace ends before a decision".into());
    }
    Ok(check)
}

fn valid_subject(subject: &Subject) -> Result<()> {
    valid_hash(&subject.candidate_blake3)?;
    valid_hash(&subject.checked_source_blake3)?;
    valid_hash(&subject.checker_blake3)
}

fn valid_hash(hash: &str) -> Result<()> {
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "An acceptance identity is not a BLAKE3 digest"
    );
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Evidence {
    pub path: PathBuf,
    pub blake3: String,
    pub events: usize,
    pub accepted: bool,
}

pub(crate) fn record(
    session: &Session,
    relative: &str,
    trace: &Trace,
    accepted: bool,
) -> Result<Evidence> {
    session.write(relative, trace)?;
    let check = validate_trace(trace)?;
    ensure!(
        check.valid && check.accepted == accepted,
        "The recorded repair acceptance trace is invalid: {:?}",
        check
    );
    let path = session.root.join(relative);
    Ok(Evidence {
        blake3: hash_file(&path)?,
        path,
        events: trace.events.len(),
        accepted,
    })
}

fn read_trace(path: &Path) -> Result<Trace> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_TRACE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_TRACE_BYTES,
        "The acceptance trace exceeds 64 KiB"
    );
    let trace: Trace = serde_json::from_slice(&bytes)
        .with_context(|| format!("Read acceptance trace {}", path.display()))?;
    Ok(trace)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    path: PathBuf,
    blake3: String,
}

fn artifact(path: &Path) -> Result<Artifact> {
    Ok(Artifact {
        path: path.to_owned(),
        blake3: hash_file(path)?,
    })
}

#[derive(Serialize)]
struct Case {
    name: String,
    kind: &'static str,
    expected_valid: bool,
    matched: bool,
    trace: Option<Artifact>,
    check: engine::Check,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 4],
    executable: Option<Artifact>,
    sources: Vec<Artifact>,
    cases: Vec<Case>,
    refinement: Option<admission::Refinement>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    for path in &options.trace {
        if path.is_file() {
            continue;
        }
        ensure!(
            !path.exists(),
            "The repair trace is not a file at {}",
            path.display()
        );
        bail!("The repair trace is absent at {}", path.display());
    }
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        scope: "Finite Rust repair acceptance checks and recorded trace conformance. No new proof of a candidate or compiler correctness.",
        assumptions: [
            "The finite model uses a strict increasing rank. It does not cover arbitrary temporal logic or cyclic protocols.",
            "Recorded contract checks, source hashes, verifier results, and assumption audits remain trusted observations.",
            "Checker artifact identity still depends on the existing final checker identity audit.",
            "Stateright, its state fingerprints, the Rust compiler, and the host OS remain trusted.",
        ],
        executable: None,
        sources: Vec::new(),
        cases: Vec::new(),
        refinement: None,
        detail: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(super::sentence(format!("{error:#}")));
    }
    if report.outcome == Outcome::Pass {
        report.detail = Some(pass_detail(report.cases.len()));
    } else if report.detail.is_none()
        && let Some(case) = report.cases.iter().find(|case| !case.matched)
    {
        report.detail = Some(super::sentence(format!(
            "The {} case ended with {}",
            case.name,
            case.check.outcome.label()
        )));
    } else if report.detail.is_none()
        && let Some(refinement) = report.refinement.as_ref().filter(|value| !value.passed)
    {
        let detail = refinement
            .detail
            .clone()
            .unwrap_or_else(|| "The production admission refinement check failed".to_owned());
        report.detail = Some(super::sentence(detail));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

/// The pass sentence names the acceptance cases.
fn pass_detail(cases: usize) -> String {
    format!("Every one of the {cases} repair acceptance cases passed within the finite model.")
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.check_storage()?;
    report.executable = Some(artifact(&std::env::current_exe()?.canonicalize()?)?);
    for (name, bytes) in [
        ("repair-protocol.rs", include_bytes!("mod.rs").as_slice()),
        (
            "repair-protocol-model.rs",
            include_bytes!("model.rs").as_slice(),
        ),
        (
            "repair-protocol-engine.rs",
            include_bytes!("engine.rs").as_slice(),
        ),
        (
            "repair-admission.rs",
            include_bytes!("admission.rs").as_slice(),
        ),
        ("repair.rs", include_bytes!("../repair.rs").as_slice()),
        (
            "repair-checker.rs",
            include_bytes!("../repair_checker.rs").as_slice(),
        ),
        (
            "repair-audit.rs",
            include_bytes!("../repair_audit.rs").as_slice(),
        ),
        (
            "repair-contract.rs",
            include_bytes!("../repair_contract.rs").as_slice(),
        ),
        ("main.rs", include_bytes!("../../main.rs").as_slice()),
        ("validation.rs", include_bytes!("../mod.rs").as_slice()),
        (
            "Cargo.toml",
            include_bytes!("../../../Cargo.toml").as_slice(),
        ),
        (
            "Cargo.lock",
            include_bytes!("../../../Cargo.lock").as_slice(),
        ),
        (
            "rust-toolchain.toml",
            include_bytes!("../../../rust-toolchain.toml").as_slice(),
        ),
    ] {
        let relative = format!("sources/{name}");
        let path = session.root.join(&relative);
        fs::create_dir_all(path.parent().context("The source snapshot has no parent")?)?;
        use std::io::Write;
        let mut file = session.budget.create_stdout(&path)?;
        file.write_all(bytes)?;
        report.sources.push(artifact(&path)?);
    }
    let refinement = admission::check();
    session.write("admission/refinement.json", &refinement)?;
    report.refinement = Some(refinement);
    for (name, unsafe_control) in [
        ("acceptance-model", false),
        ("unsafe-acceptance-control", true),
    ] {
        let check = engine::check(session, name, unsafe_control, None)?;
        let matched = check.completed
            && if unsafe_control {
                check.outcome == Outcome::Fail
                    && check
                        .counterexample
                        .as_ref()
                        .is_some_and(|saved| saved.property == "AcceptedRequiresFrozenClaims")
            } else {
                check.outcome == Outcome::Pass
            };
        let stopped = !check.completed;
        let outcome = check.outcome;
        report.cases.push(Case {
            name: name.into(),
            kind: if unsafe_control {
                "model_control"
            } else {
                "model"
            },
            expected_valid: !unsafe_control,
            matched,
            trace: None,
            check,
        });
        if stopped {
            report.outcome = outcome;
            return Ok(());
        }
    }
    for (name, trace, expected_valid) in controls() {
        let relative = format!("traces/{name}.json");
        session.write(&relative, &trace)?;
        let saved = artifact(&session.root.join(relative))?;
        let check = engine::check(session, &name, false, Some(&saved.path))?;
        let matched = check.completed
            && check
                .trace
                .as_ref()
                .is_some_and(|check| check.valid == expected_valid);
        report.cases.push(Case {
            name,
            kind: "control",
            expected_valid,
            matched,
            trace: Some(saved),
            check,
        });
    }
    for (index, path) in options.trace.iter().enumerate() {
        let trace = read_trace(path)?;
        let name = format!("imported-{index:04}");
        let relative = format!("traces/{name}.json");
        session.write(&relative, &trace)?;
        let saved = artifact(&session.root.join(relative))?;
        let check = engine::check(session, &name, false, Some(&saved.path))?;
        let matched = check.completed && check.trace.as_ref().is_some_and(|check| check.valid);
        report.cases.push(Case {
            name,
            kind: "imported",
            expected_valid: true,
            matched,
            trace: Some(saved),
            check,
        });
    }
    report.outcome = if !report
        .refinement
        .as_ref()
        .is_some_and(|refinement| refinement.passed)
    {
        Outcome::Fail
    } else if report.cases.iter().all(|case| case.matched) {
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

fn controls() -> Vec<(String, Trace, bool)> {
    let hash = |text: &str| blake3::hash(text.as_bytes()).to_hex().to_string();
    let frozen = FrozenBindings {
        original_source_blake3: hash("synthetic original"),
        contract_blake3: hash("synthetic claim"),
        harness_blake3: None,
    };
    let subject = Subject {
        candidate_blake3: hash("synthetic candidate"),
        checked_source_blake3: hash("synthetic checked source"),
        checker_blake3: hash("synthetic checker"),
    };
    let accepted = Trace {
        schema: 1,
        task: "synthetic-acceptance-control".into(),
        frozen: Some(frozen.clone()),
        subject: Some(subject.clone()),
        events: vec![
            Event::FrozenClaims {
                matched: true,
                bindings: frozen,
            },
            Event::Executable { matched: true },
            Event::SourceBound {
                subject: subject.clone(),
            },
            Event::Verus {
                verdict: Verdict::Pass,
                subject: subject.clone(),
            },
            Event::Lean {
                verdict: Verdict::Pass,
                subject: subject.clone(),
            },
            Event::Audit {
                verdict: Verdict::Pass,
                subject: subject.clone(),
            },
            Event::FinalIdentity {
                matched: true,
                subject: subject.clone(),
            },
            Event::Accepted {},
        ],
    };
    let mut cases = vec![("valid-acceptance".into(), accepted.clone(), true)];
    for (stage, index) in [("verus", 3), ("lean", 4), ("audit", 5)] {
        for verdict in [
            Verdict::Fail,
            Verdict::Unknown,
            Verdict::Unsupported,
            Verdict::Timeout,
            Verdict::StorageLimit,
            Verdict::CheckerError,
        ] {
            let mut trace = accepted.clone();
            match &mut trace.events[index] {
                Event::Verus { verdict: value, .. }
                | Event::Lean { verdict: value, .. }
                | Event::Audit { verdict: value, .. } => *value = verdict,
                _ => unreachable!(),
            }
            if stage == "lean" {
                trace.events.remove(5);
            }
            cases.push((format!("non-pass-{stage}-{verdict:?}"), trace, false));
        }
    }
    for (name, index) in [
        ("missing-frozen-claims", 0),
        ("missing-executable-check", 1),
        ("missing-source-binding", 2),
        ("missing-verus", 3),
        ("missing-lean", 4),
        ("missing-audit", 5),
        ("missing-final-identity", 6),
    ] {
        let mut trace = accepted.clone();
        trace.events.remove(index);
        cases.push((name.into(), trace, false));
    }
    let mut mismatch = accepted.clone();
    if let Event::Lean { subject, .. } = &mut mismatch.events[4] {
        subject.candidate_blake3 = hash("other candidate");
    }
    cases.push(("candidate-identity-mismatch".into(), mismatch, false));
    let mut mismatch = accepted.clone();
    if let Event::Verus { subject, .. } = &mut mismatch.events[3] {
        subject.checked_source_blake3 = hash("other checked source");
    }
    cases.push(("checked-source-mismatch".into(), mismatch, false));
    let mut mismatch = accepted.clone();
    if let Event::Audit { subject, .. } = &mut mismatch.events[5] {
        subject.checker_blake3 = hash("other checker");
    }
    cases.push(("checker-identity-mismatch".into(), mismatch, false));
    let mut failed_audit = accepted.clone();
    if let Event::Audit { verdict, .. } = &mut failed_audit.events[5] {
        *verdict = Verdict::CheckerError;
    }
    cases.push(("failed-assumption-audit".into(), failed_audit, false));
    let mut changed_claim = accepted.clone();
    if let Event::FrozenClaims { bindings, .. } = &mut changed_claim.events[0] {
        bindings.contract_blake3 = hash("changed claim");
    }
    cases.push(("changed-frozen-claim".into(), changed_claim, false));
    let mut incomplete = accepted.clone();
    incomplete.events.pop();
    cases.push(("incomplete-decision".into(), incomplete, false));
    let mut trailing = accepted;
    trailing.events.push(Event::Rejected {});
    cases.push(("event-after-decision".into(), trailing, false));
    let mut rejected = Trace::new("synthetic-early-rejection");
    rejected.events.push(Event::Rejected {});
    cases.push(("valid-early-rejection".into(), rejected, true));
    cases
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass sentence names the acceptance cases.
    #[test]
    fn a_repair_pass_names_its_cases() {
        assert_eq!(
            pass_detail(36),
            "Every one of the 36 repair acceptance cases passed within the finite model."
        );
    }
}

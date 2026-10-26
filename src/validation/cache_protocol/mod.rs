//! Check finite cache decisions and recorded revision observations with native Rust.

mod engine;
mod model;
mod trace;

use super::{CommonOptions, Outcome, Session};
use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
pub(crate) use trace::{Artifact, Identity, Recorder, TraceCheck, artifact};
use trace::{Event, Trace, read_trace};

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Add a schema 1 cache trace from a revision campaign.
    #[arg(long)]
    pub trace: Vec<PathBuf>,
}

#[derive(Args, Debug)]
pub struct WorkerOptions {
    #[arg(long)]
    out: PathBuf,
    #[arg(long, conflicts_with_all = ["trace", "replay"])]
    unsafe_control: bool,
    #[arg(long, conflicts_with_all = ["trace", "replay"])]
    library: bool,
    #[arg(long, conflicts_with = "replay")]
    trace: Option<PathBuf>,
    #[arg(long)]
    replay: Option<PathBuf>,
}

pub fn run_worker(options: WorkerOptions) -> Result<bool> {
    engine::worker(options)
}

#[derive(Serialize)]
struct Case {
    name: String,
    kind: &'static str,
    expected_valid: bool,
    matched: bool,
    input: Option<Artifact>,
    check: engine::Check,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 4],
    checker: (&'static str, &'static str),
    executable: Option<Artifact>,
    sources: Vec<Artifact>,
    cases: Vec<Case>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        scope: "Finite cache publication and reuse decisions with native trace checks. This does not prove compiler correctness or upstream cache internals.",
        assumptions: [
            "The finite model uses an increasing rank and key equality. It does not cover arbitrary cyclic protocols or temporal logic.",
            "Declared source files, dependency files, compiler records, command configuration, and observed daemon epochs define the input boundary.",
            "Compiler markers, file observations, expected runtime results, and imported traces remain trusted observations. Internal cache hits remain unmeasured.",
            "Stateright, its state fingerprints, the Rust compiler, the host OS, and artifact capture remain trusted.",
        ],
        checker: ("stateright", "0.31.0"),
        executable: None,
        sources: Vec::new(),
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
    for (name, bytes) in [
        ("cache-protocol.rs", include_bytes!("mod.rs").as_slice()),
        ("cache-model.rs", include_bytes!("model.rs").as_slice()),
        ("cache-engine.rs", include_bytes!("engine.rs").as_slice()),
        ("cache-trace.rs", include_bytes!("trace.rs").as_slice()),
        ("revisions.rs", include_bytes!("../revisions.rs").as_slice()),
        ("daemon.rs", include_bytes!("../daemon.rs").as_slice()),
        ("validation.rs", include_bytes!("../mod.rs").as_slice()),
        ("process.rs", include_bytes!("../../process.rs").as_slice()),
        ("storage.rs", include_bytes!("../../storage.rs").as_slice()),
        ("main.rs", include_bytes!("../../main.rs").as_slice()),
        (
            "Cargo.lock",
            include_bytes!("../../../Cargo.lock").as_slice(),
        ),
        (
            "rust-toolchain.toml",
            include_bytes!("../../../rust-toolchain.toml").as_slice(),
        ),
    ] {
        let path = session.root.join("compiled-sources").join(name);
        fs::create_dir_all(
            path.parent()
                .context("The source snapshot has no directory")?,
        )?;
        fs::write(&path, bytes)?;
        report.sources.push(artifact(&path)?);
    }
    for (name, library) in [("executable-model", false), ("library-model", true)] {
        let check = engine::check(session, name, library, false, None, None)?;
        let completed = check.completed;
        report.cases.push(Case {
            name: name.into(),
            kind: "model",
            expected_valid: true,
            matched: completed && check.outcome == Outcome::Pass,
            input: None,
            check,
        });
        if !completed {
            return finish_cases(report);
        }
    }
    let check = engine::check(session, "stale-reuse-control", false, true, None, None)?;
    let matched =
        check.completed && check.outcome == Outcome::Fail && check.counterexample.is_some();
    let saved = check
        .counterexample
        .as_ref()
        .map(|saved| {
            session.write("counterexample.json", saved)?;
            artifact(&session.root.join("counterexample.json"))
        })
        .transpose()?;
    let completed = check.completed;
    report.cases.push(Case {
        name: "stale-reuse-control".into(),
        kind: "model_control",
        expected_valid: false,
        matched,
        input: saved.clone(),
        check,
    });
    if !completed {
        return finish_cases(report);
    }
    if let Some(saved) = saved {
        let replay = engine::check(
            session,
            "stale-reuse-replay",
            false,
            false,
            None,
            Some(&saved.path),
        )?;
        let original = report
            .cases
            .last()
            .unwrap()
            .check
            .counterexample
            .as_ref()
            .unwrap();
        let matched = replay.completed
            && replay.outcome == Outcome::Fail
            && replay
                .counterexample
                .as_ref()
                .is_some_and(|counterexample| {
                    counterexample.property == original.property
                        && counterexample.steps == original.steps
                });
        report.cases.push(Case {
            name: "stale-reuse-replay".into(),
            kind: "reproduction",
            expected_valid: false,
            matched,
            input: Some(saved),
            check: replay,
        });
    }
    let mut controls_added = false;
    for (index, path) in options.trace.iter().enumerate() {
        let trace = read_trace(path)?;
        let name = format!("imported-{index:04}");
        let snapshot = session.root.join("traces").join(format!("{name}.json"));
        session.write(&format!("traces/{name}.json"), &trace)?;
        let check = engine::check(session, &name, false, false, Some(&snapshot), None)?;
        let valid = check.completed && check.outcome == Outcome::Pass;
        report.cases.push(Case {
            name,
            kind: "imported",
            expected_valid: true,
            matched: valid,
            input: Some(artifact(&snapshot)?),
            check,
        });
        if valid
            && !controls_added
            && trace
                .events
                .iter()
                .any(|event| matches!(event, Event::Report { success: true }))
        {
            add_trace_controls(session, report, &trace)?;
            controls_added = true;
        }
    }
    finish_cases(report)
}

fn add_trace_controls(session: &mut Session, report: &mut Report, trace: &Trace) -> Result<()> {
    for name in [
        "stale-source",
        "stale-dependency",
        "stale-compiler",
        "stale-configuration",
        "stale-epoch",
    ] {
        let mut changed = trace.clone();
        let binding = changed
            .events
            .iter_mut()
            .find_map(|event| match event {
                Event::Bind { binding } => Some(binding),
                _ => None,
            })
            .context("The successful cache trace has no artifact binding")?;
        let field = match name {
            "stale-source" => &mut binding.inputs.source_blake3,
            "stale-dependency" => &mut binding.inputs.dependency_blake3,
            "stale-compiler" => &mut binding.inputs.compiler_blake3,
            "stale-configuration" => &mut binding.inputs.configuration_blake3,
            _ => &mut binding.epoch,
        };
        field.replace_range(..1, if field.starts_with('0') { "1" } else { "0" });
        let relative = format!("traces/{name}.json");
        session.write(&relative, &changed)?;
        let path = session.root.join(relative);
        let check = engine::check(session, name, false, false, Some(&path), None)?;
        let matched = check.completed
            && check.outcome == Outcome::Fail
            && check.trace.as_ref().is_some_and(|trace| !trace.valid);
        report.cases.push(Case {
            name: name.into(),
            kind: "trace_control",
            expected_valid: false,
            matched,
            input: Some(artifact(&path)?),
            check,
        });
    }
    Ok(())
}

fn finish_cases(report: &mut Report) -> Result<()> {
    report.outcome = if report.cases.iter().all(|case| case.matched) {
        Outcome::Pass
    } else if let Some(case) = report.cases.iter().find(|case| !case.check.completed) {
        case.check.outcome
    } else {
        Outcome::Fail
    };
    Ok(())
}

#[derive(Serialize)]
pub(crate) struct RecordedTrace {
    pub artifact: Artifact,
    pub check: TraceCheck,
}

#[derive(Default)]
pub(crate) struct Recordings {
    entries: std::collections::BTreeMap<PathBuf, (Recorder, PathBuf, usize)>,
}

impl Recordings {
    pub(crate) fn request<'a>(
        &'a mut self,
        session: &Session,
        scope: &Path,
        executable: bool,
        epoch: &str,
        inputs: Identity,
    ) -> Result<(&'a mut Recorder, PathBuf)> {
        let relative = scope
            .strip_prefix(&session.root)
            .context("The artifact scope is outside the run")?;
        let directory = session.root.join("cache-protocol").join(relative);
        let entry = self.entries.entry(scope.to_owned()).or_insert_with(|| {
            (
                Recorder::new(scope.to_owned(), executable, epoch.into()),
                directory.join("trace.json"),
                0,
            )
        });
        let index = entry.2;
        entry.0.begin(inputs, epoch)?;
        entry.0.lookup(false)?;
        entry.2 += 1;
        Ok((&mut entry.0, directory.join(format!("{index:04}.artifact"))))
    }

    pub(crate) fn save(&self) -> Result<Vec<RecordedTrace>> {
        self.entries
            .values()
            .map(|(recorder, path, _)| {
                let check = recorder.save(path)?;
                Ok(RecordedTrace {
                    artifact: artifact(path)?,
                    check,
                })
            })
            .collect()
    }
}

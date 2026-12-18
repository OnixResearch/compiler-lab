//! Check finite cache decisions and recorded revision observations with native Rust.

mod concurrent;
mod engine;
mod model;
mod native;
mod probe;
mod trace;

use super::{CommonOptions, Outcome, Session};
use anyhow::{Context, Result, ensure};
use clap::Args;
pub use native::{
    ActorGate as NativeActorGate, ActorRequest as NativeActorRequest, Role as NativeActorRole,
};
pub use probe::{CacheEvent, CacheProbe};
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
    /// Set the actor bound for the concurrent BuildCache model.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(2..=3))]
    pub actors: u8,
    /// Set the key bound for the concurrent BuildCache model.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(2..=3))]
    pub keys: u8,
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
    #[arg(long, conflicts_with_all = ["trace", "replay", "library", "concurrent_replay", "native", "native_actor"])]
    concurrent: bool,
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(2..=3))]
    actors: u8,
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(2..=3))]
    keys: u8,
    #[arg(long, conflicts_with_all = ["trace", "replay", "library", "unsafe_control", "native", "native_actor"])]
    concurrent_replay: Option<PathBuf>,
    #[arg(long, value_enum, requires = "native_schedule", conflicts_with_all = ["trace", "replay", "library", "unsafe_control", "native_actor"])]
    native: Option<native::Scenario>,
    #[arg(long, requires = "native")]
    native_schedule: Option<PathBuf>,
    #[arg(long, value_enum, requires_all = ["native_root", "native_control"], conflicts_with_all = ["trace", "replay", "library", "unsafe_control"])]
    native_actor: Option<native::Role>,
    #[arg(long, requires = "native_actor")]
    native_root: Option<PathBuf>,
    #[arg(long, requires = "native_actor")]
    native_control: Option<PathBuf>,
}

pub fn run_worker(
    options: WorkerOptions,
    native_actor: fn(NativeActorRequest) -> Result<bool>,
) -> Result<bool> {
    engine::worker(options, native_actor)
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
struct Bounds {
    selected: concurrent::Config,
    default_actors: u8,
    default_keys: u8,
    actor_range_inclusive: [u8; 2],
    key_range_inclusive: [u8; 2],
    scheduled_actor_key_pairs: [[u8; 2]; 2],
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    scope: &'static str,
    assumptions: [&'static str; 6],
    concurrent_bounds: Bounds,
    checker: (&'static str, &'static str),
    executable: Option<Artifact>,
    sources: Vec<Artifact>,
    cases: Vec<Case>,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    for path in &options.trace {
        ensure!(
            path.is_file(),
            "The cache trace is absent at {}",
            path.display()
        );
    }
    let mut session = options.common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 2,
        outcome: Outcome::Unverified,
        scope: "Finite compiler-cache decisions, concurrent BuildCache operations, model replay, native schedules, and imported traces. This does not prove compiler correctness.",
        assumptions: [
            "The compiler-cache decision model uses an increasing rank and key equality. It does not cover arbitrary cyclic protocols.",
            "Declared source files, dependency files, compiler records, command configuration, and observed daemon epochs define the input boundary.",
            "Compiler markers, file observations, expected runtime results, and imported traces remain trusted observations. Internal cache hits remain unmeasured.",
            "Stateright, its state fingerprints, the Rust compiler, the host OS, and artifact capture remain trusted.",
            "The concurrent model gives each actor one bounded operation and at most one publication interruption. Fair enabled transitions and eventual OS lock release permit completion.",
            "The cache model assumes advisory locks, atomic same-filesystem rename, sufficient storage, and no external cache writer. Native schedules use synthetic inputs with real BuildCache operations.",
        ],
        checker: ("stateright", "0.31.0"),
        concurrent_bounds: Bounds {
            selected: concurrent::Config {
                actors: options.actors,
                keys: options.keys,
                unsealed_control: false,
            },
            default_actors: 2,
            default_keys: 2,
            actor_range_inclusive: [2, 3],
            key_range_inclusive: [2, 3],
            scheduled_actor_key_pairs: [[3, 2], [2, 3]],
        },
        executable: None,
        sources: Vec::new(),
        cases: Vec::new(),
        detail: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(super::sentence(format!("{error:#}")));
    }
    if report.outcome == Outcome::Pass {
        let states = report
            .cases
            .iter()
            .map(|case| case.check.generated_states)
            .sum::<usize>();
        report.detail = Some(pass_detail(report.cases.len(), states));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

/// The pass sentence names the cases and the generated states.
fn pass_detail(cases: usize, states: usize) -> String {
    format!(
        "Every one of the {cases} cache cases passed, and they generated {states} states within the finite bounds."
    )
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.check_storage()?;
    report.executable = Some(artifact(&std::env::current_exe()?.canonicalize()?)?);
    for (name, bytes) in [
        ("cache-protocol.rs", include_bytes!("mod.rs").as_slice()),
        ("cache-model.rs", include_bytes!("model.rs").as_slice()),
        ("cache-engine.rs", include_bytes!("engine.rs").as_slice()),
        ("cache-trace.rs", include_bytes!("trace.rs").as_slice()),
        (
            "cache-concurrent.rs",
            include_bytes!("concurrent.rs").as_slice(),
        ),
        ("cache-native.rs", include_bytes!("native.rs").as_slice()),
        ("cache-probe.rs", include_bytes!("probe.rs").as_slice()),
        (
            "coverage-cache.rs",
            include_bytes!("../../coverage_cache.rs").as_slice(),
        ),
        (
            "coverage-map.rs",
            include_bytes!("../../coverage_map.rs").as_slice(),
        ),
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
            kind: "model_replay",
            expected_valid: false,
            matched,
            input: Some(saved),
            check: replay,
        });
    }
    if !add_concurrent_cases(session, options, report)? {
        return finish_cases(report);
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

fn add_concurrent_cases(
    session: &mut Session,
    options: &Options,
    report: &mut Report,
) -> Result<bool> {
    let config = concurrent::Config {
        actors: options.actors,
        keys: options.keys,
        unsealed_control: false,
    };
    let check = engine::concurrent_check(session, "concurrent-build-cache", config, None, None)?;
    let completed = check.completed;
    report.cases.push(Case {
        name: "concurrent-build-cache".into(),
        kind: "model",
        expected_valid: true,
        matched: completed && check.outcome == Outcome::Pass,
        input: None,
        check,
    });
    if !completed {
        return Ok(false);
    }
    let broken = concurrent::Config {
        unsealed_control: true,
        ..config
    };
    let check =
        engine::concurrent_check(session, "unsealed-publication-control", broken, None, None)?;
    let counterexample = check
        .concurrent
        .as_ref()
        .and_then(|checked| checked.counterexample.as_ref());
    let saved = counterexample
        .map(|saved| {
            session.write("concurrent-counterexample.json", saved)?;
            artifact(&session.root.join("concurrent-counterexample.json"))
        })
        .transpose()?;
    let original = counterexample.cloned();
    let completed = check.completed;
    report.cases.push(Case {
        name: "unsealed-publication-control".into(),
        kind: "model_control",
        expected_valid: false,
        matched: completed && check.outcome == Outcome::Fail && saved.is_some(),
        input: saved.clone(),
        check,
    });
    if !completed {
        return Ok(false);
    }
    let native_control = saved.clone();
    if let Some(saved) = saved {
        let check = engine::concurrent_check(
            session,
            "unsealed-publication-replay",
            config,
            Some(&saved.path),
            None,
        )?;
        let matched = check.completed
            && check.outcome == Outcome::Fail
            && check
                .concurrent
                .as_ref()
                .and_then(|checked| checked.counterexample.as_ref())
                .zip(original.as_ref())
                .is_some_and(|(replayed, original)| {
                    replayed.config == original.config
                        && replayed.property == original.property
                        && replayed.steps == original.steps
                });
        let completed = check.completed;
        report.cases.push(Case {
            name: "unsealed-publication-replay".into(),
            kind: "model_replay",
            expected_valid: false,
            matched,
            input: Some(saved),
            check,
        });
        if !completed {
            return Ok(false);
        }
    }
    for scenario in native::Scenario::ALL {
        let name = scenario.name();
        let control = if matches!(scenario, native::Scenario::ProtectedCopyEviction) {
            None
        } else {
            native_control.clone()
        };
        let schedule = concurrent::representative(config, name, control)?;
        let relative = format!("schedules/{name}.json");
        session.write(&relative, &schedule)?;
        let input = artifact(&session.root.join(relative))?;
        let check =
            engine::concurrent_check(session, name, config, None, Some((scenario, &input.path)))?;
        let completed = check.completed;
        report.cases.push(Case {
            name: name.into(),
            kind: "native_reproduction",
            expected_valid: true,
            matched: completed && check.outcome == Outcome::Pass,
            input: Some(input),
            check,
        });
        if !completed {
            return Ok(false);
        }
    }
    Ok(true)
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
        report.detail = Some(super::sentence(match &case.check.detail {
            Some(detail) => format!("Case {} stopped: {detail}", case.name),
            None => format!(
                "Case {} ended with {}",
                case.name,
                case.check.outcome.label()
            ),
        }));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass sentence counts the cases and the generated states.
    #[test]
    fn a_cache_pass_names_its_states() {
        assert_eq!(
            pass_detail(2, 1355),
            "Every one of the 2 cache cases passed, and they generated 1355 states within the finite bounds."
        );
    }
}

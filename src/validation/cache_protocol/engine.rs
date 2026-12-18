//! Run cache model checks and trace checks through bounded native workers.

use super::WorkerOptions;
use super::model::{Action, Config, Protocol, State};
use super::trace::{Artifact, TraceCheck, artifact, read_trace, validate_trace};
use crate::process::ProcessStatus;
use crate::validation::{Outcome, Session};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use stateright::{Checker, Expectation, HasDiscoveries, Model};
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Counterexample {
    pub config: Config,
    pub property: String,
    pub steps: Vec<(State, Option<Action>)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Evidence {
    command: Artifact,
    process: Artifact,
    result: Option<Artifact>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub outcome: Outcome,
    pub completed: bool,
    pub distinct_states: usize,
    pub generated_states: usize,
    pub properties: Vec<String>,
    pub counterexample: Option<Counterexample>,
    pub trace: Option<TraceCheck>,
    pub concurrent: Option<super::concurrent::Check>,
    pub native: Option<super::native::Check>,
    pub detail: Option<String>,
    evidence: Option<Evidence>,
}

impl Check {
    pub fn empty(outcome: Outcome) -> Self {
        Self {
            outcome,
            completed: false,
            distinct_states: 0,
            generated_states: 0,
            properties: Vec::new(),
            counterexample: None,
            trace: None,
            concurrent: None,
            native: None,
            detail: None,
            evidence: None,
        }
    }
}

pub(super) fn check(
    session: &mut Session,
    label: &str,
    library: bool,
    unsafe_control: bool,
    trace: Option<&Path>,
    replay: Option<&Path>,
) -> Result<Check> {
    let directory = session.root.join("cases").join(label);
    fs::create_dir_all(&directory)?;
    let result_path = directory.join("result.json");
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("__cache-protocol-check")
        .arg("--out")
        .arg(&result_path);
    if library {
        command.arg("--library");
    }
    if unsafe_control {
        command.arg("--unsafe-control");
    }
    if let Some(trace) = trace {
        command.arg("--trace").arg(trace);
    }
    if let Some(replay) = replay {
        command.arg("--replay").arg(replay);
    }
    capture(session, label, &result_path, command)
}

pub(super) fn concurrent_check(
    session: &mut Session,
    label: &str,
    config: super::concurrent::Config,
    replay: Option<&Path>,
    native: Option<(super::native::Scenario, &Path)>,
) -> Result<Check> {
    config.validate()?;
    let directory = session.root.join("cases").join(label);
    fs::create_dir_all(&directory)?;
    let result_path = directory.join("result.json");
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("__cache-protocol-check")
        .arg("--out")
        .arg(&result_path)
        .arg("--actors")
        .arg(config.actors.to_string())
        .arg("--keys")
        .arg(config.keys.to_string());
    if let Some((scenario, schedule)) = native {
        command
            .arg("--native")
            .arg(scenario.name())
            .arg("--native-schedule")
            .arg(schedule);
    } else if let Some(replay) = replay {
        command.arg("--concurrent-replay").arg(replay);
    } else {
        command.arg("--concurrent");
        if config.unsealed_control {
            command.arg("--unsafe-control");
        }
    }
    capture(session, label, &result_path, command)
}

fn capture(
    session: &mut Session,
    label: &str,
    result_path: &Path,
    mut command: Command,
) -> Result<Check> {
    let archive = session.command_archive(label, &command)?;
    let output = session.capture(&mut command, &archive, None)?;
    let mut check = match output.status {
        ProcessStatus::Timeout => Check::empty(Outcome::Timeout),
        ProcessStatus::StorageLimit => Check::empty(Outcome::StorageLimit),
        ProcessStatus::Success | ProcessStatus::Failure => {
            ensure!(
                matches!(output.exit_code, Some(0 | 1)),
                "The cache protocol worker failed: {}",
                output.stderr
            );
            let checked: Check = serde_json::from_slice(
                &fs::read(result_path).context("Read the cache protocol worker result")?,
            )?;
            ensure!(
                checked.completed || checked.outcome == Outcome::Fail,
                "The cache protocol worker did not finish"
            );
            ensure!(
                matches!(checked.outcome, Outcome::Pass | Outcome::Fail)
                    && (output.exit_code == Some(0)) == (checked.outcome == Outcome::Pass),
                "The cache protocol worker status differs from its result"
            );
            checked
        }
    };
    check.evidence = Some(Evidence {
        command: artifact(&archive.join("command.json"))?,
        process: artifact(&archive.join("process.json"))?,
        result: result_path
            .is_file()
            .then(|| artifact(result_path))
            .transpose()?,
    });
    Ok(check)
}

pub(super) fn worker(
    options: WorkerOptions,
    native_actor: fn(super::NativeActorRequest) -> Result<bool>,
) -> Result<bool> {
    if let Some(role) = options.native_actor {
        return native_actor(super::NativeActorRequest {
            out: options.out,
            root: options
                .native_root
                .context("The native actor has no cache directory")?,
            control: options
                .native_control
                .context("The native actor has no control socket")?,
            role,
        });
    }
    let checked = if let Some(scenario) = options.native {
        let native = super::native::run(
            &options.out,
            scenario,
            options
                .native_schedule
                .as_deref()
                .context("The native schedule is absent")?,
        )?;
        let mut check = Check::empty(if native.valid {
            Outcome::Pass
        } else {
            Outcome::Fail
        });
        check.completed = native.completed;
        check.detail = native.detail.clone();
        check.native = Some(native);
        check
    } else if options.concurrent || options.concurrent_replay.is_some() {
        let concurrent = if let Some(path) = options.concurrent_replay {
            let metadata = fs::metadata(&path)?;
            ensure!(
                metadata.len() <= 4 * 1024 * 1024,
                "The concurrent schedule exceeds 4 MiB"
            );
            super::concurrent::replay(serde_json::from_slice(&fs::read(path)?)?)?
        } else {
            super::concurrent::check(super::concurrent::Config {
                actors: options.actors,
                keys: options.keys,
                unsealed_control: options.unsafe_control,
            })?
        };
        let mut check = Check::empty(if concurrent.valid {
            Outcome::Pass
        } else {
            Outcome::Fail
        });
        check.completed = concurrent.completed;
        check.distinct_states = concurrent.distinct_states;
        check.generated_states = concurrent.generated_states;
        check.properties = concurrent.properties.clone();
        check.concurrent = Some(concurrent);
        check
    } else if let Some(path) = options.trace {
        let trace = read_trace(&path)?;
        let validated = validate_trace(&trace)?;
        let mut check = Check::empty(if validated.valid {
            Outcome::Pass
        } else {
            Outcome::Fail
        });
        check.completed = true;
        check.trace = Some(validated);
        check
    } else if let Some(path) = options.replay {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 4 * 1024 * 1024,
            "The counterexample exceeds 4 MiB"
        );
        replay(serde_json::from_slice(&bytes)?)?
    } else {
        let config = Config {
            requests: 2,
            needs_execution: !options.library,
            allow_stale_reuse: options.unsafe_control,
        };
        let checker = Protocol::new(config)
            .checker()
            .finish_when(HasDiscoveries::AnyOf(BTreeSet::new()))
            .spawn_bfs()
            .join();
        let properties = checker.model().properties();
        let mut discoveries = checker.discoveries();
        let failed = properties
            .iter()
            .find(|property| discoveries.contains_key(property.name));
        let counterexample = failed.map(|property| Counterexample {
            config,
            property: property.name.into(),
            steps: discoveries.remove(property.name).unwrap().into_vec(),
        });
        Check {
            outcome: if counterexample.is_none() {
                Outcome::Pass
            } else {
                Outcome::Fail
            },
            completed: checker.is_done(),
            distinct_states: checker.unique_state_count(),
            generated_states: checker.state_count(),
            properties: properties
                .iter()
                .map(|property| property.name.to_owned())
                .collect(),
            counterexample,
            trace: None,
            concurrent: None,
            native: None,
            detail: None,
            evidence: None,
        }
    };
    let mut file = fs::File::create(options.out)?;
    serde_json::to_writer_pretty(&mut file, &checked)?;
    file.sync_all()?;
    Ok(checked.outcome == Outcome::Pass)
}

fn replay(saved: Counterexample) -> Result<Check> {
    ensure!(
        saved.config.requests == 2 && saved.config.allow_stale_reuse,
        "The counterexample configuration is not a cache control"
    );
    ensure!(
        !saved.steps.is_empty() && saved.steps.len() <= 64,
        "The counterexample state count is invalid"
    );
    let model = Protocol::new(saved.config);
    let mut state = model.initial();
    for (index, (recorded, action)) in saved.steps.iter().enumerate() {
        ensure!(
            *recorded == state,
            "The counterexample state differs at step {index}"
        );
        match action {
            Some(action) => {
                ensure!(
                    index + 1 < saved.steps.len(),
                    "The final counterexample state has an action"
                );
                state = model
                    .step(&state, action)
                    .context("The counterexample action is invalid")?;
            }
            None => ensure!(
                index + 1 == saved.steps.len(),
                "A counterexample action is absent"
            ),
        }
    }
    let property = model
        .properties()
        .into_iter()
        .find(|property| property.name == saved.property)
        .context("The counterexample property is absent")?;
    let reproduced = match property.expectation {
        Expectation::Always => !(property.condition)(&model, &state),
        Expectation::Eventually => {
            let mut actions = Vec::new();
            model.actions(&state, &mut actions);
            actions.is_empty()
                && saved
                    .steps
                    .iter()
                    .all(|(state, _)| !(property.condition)(&model, state))
        }
        Expectation::Sometimes => false,
    };
    ensure!(
        reproduced,
        "The counterexample does not reproduce its property failure"
    );
    let mut check = Check::empty(Outcome::Fail);
    check.completed = true;
    check.distinct_states = saved.steps.len();
    check.generated_states = saved.steps.len();
    check.properties.push(saved.property.clone());
    check.counterexample = Some(saved);
    Ok(check)
}

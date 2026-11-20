//! Run the native Rust checker through the bounded process runner.

use super::model::{Action, Config, Lifecycle, State};
use super::{Artifact, WorkerOptions, artifact};
use crate::process::{ProcessStatus, ProcessTrace};
use crate::validation::{Outcome, Session};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use stateright::{Checker, Expectation, HasDiscoveries, Model};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Counterexample {
    pub config: Config,
    pub property: String,
    pub steps: Vec<(State, Option<Action>)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct NativeEvidence {
    command: Artifact,
    process: Artifact,
    result: Option<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub outcome: Outcome,
    pub completed: bool,
    pub distinct_states: usize,
    pub generated_states: usize,
    pub temporal_checked: bool,
    pub checked_properties: Vec<String>,
    pub violation: Option<String>,
    pub counterexample_states: usize,
    pub failed_event: Option<usize>,
    pub counterexample: Option<Counterexample>,
    pub detail: Option<String>,
    pub evidence: Option<NativeEvidence>,
}

impl Check {
    fn empty(outcome: Outcome) -> Self {
        Self {
            outcome,
            completed: false,
            distinct_states: 0,
            generated_states: 0,
            temporal_checked: false,
            checked_properties: Vec::new(),
            violation: None,
            counterexample_states: 0,
            failed_event: None,
            counterexample: None,
            detail: None,
            evidence: None,
        }
    }
}

pub(super) fn check(
    session: &mut Session,
    label: &str,
    directory: &Path,
    trace: Option<&Path>,
    replay: Option<&Path>,
) -> Result<Check> {
    let result_path = directory.join("result.json");
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("__lifecycle-check")
        .arg("--config")
        .arg(directory.join("config.json"))
        .arg("--out")
        .arg(&result_path);
    if let Some(trace) = trace {
        command.arg("--trace").arg(trace);
    }
    if let Some(replay) = replay {
        command.arg("--replay").arg(replay);
    }
    let archive = session.command_archive(label, &command)?;
    let output = session.capture(&mut command, &archive, None)?;
    let evidence = NativeEvidence {
        command: artifact(&archive.join("command.json"))?,
        process: artifact(&archive.join("process.json"))?,
        result: if result_path.is_file() {
            Some(artifact(&result_path)?)
        } else {
            None
        },
    };
    let mut check = match output.status {
        ProcessStatus::Timeout => Check::empty(Outcome::Timeout),
        ProcessStatus::StorageLimit => Check::empty(Outcome::StorageLimit),
        ProcessStatus::Success | ProcessStatus::Failure => {
            ensure!(
                matches!(output.exit_code, Some(0 | 1)),
                "The native lifecycle worker failed: {}",
                output.stderr
            );
            let check: Check = serde_json::from_slice(
                &fs::read(&result_path).context("Read the native lifecycle result")?,
            )
            .context("Decode the native lifecycle result")?;
            ensure!(check.completed, "The native lifecycle check is incomplete");
            ensure!(
                matches!(check.outcome, Outcome::Pass | Outcome::Fail)
                    && (output.exit_code == Some(0)) == (check.outcome == Outcome::Pass),
                "The native worker exit status differs from its result"
            );
            check
        }
    };
    check.evidence = Some(evidence);
    Ok(check)
}

pub(super) fn worker(options: WorkerOptions) -> Result<bool> {
    let config: Config = serde_json::from_slice(&fs::read(&options.config)?)?;
    let check = if let Some(path) = options.trace {
        let (trace, _) = super::read_trace(&path)?;
        ensure!(
            trace.stdout_captured == config.capture_stdout
                && trace.budget_enabled == config.budget_enabled
                && !config.repeat_termination,
            "The trace configuration differs from its model"
        );
        check_trace(config, &trace)
    } else if let Some(path) = options.replay {
        let saved: Counterexample = serde_json::from_slice(&fs::read(path)?)?;
        replay(config, saved)?
    } else {
        check_model(config)
    };
    let mut file = fs::File::create(options.out)?;
    serde_json::to_writer_pretty(&mut file, &check)?;
    file.sync_all()?;
    Ok(check.outcome == Outcome::Pass)
}

fn check_model(config: Config) -> Check {
    // An empty AnyOf set disables early discovery termination.
    // The parent process enforces the timeout and storage limits.
    let checker = Lifecycle::new(config)
        .checker()
        .finish_when(HasDiscoveries::AnyOf(BTreeSet::new()))
        .spawn_bfs()
        .join();
    let model = checker.model();
    let properties = model.properties();
    let mut discoveries = checker.discoveries();
    let violation = properties
        .iter()
        .find(|property| discoveries.contains_key(property.name))
        .map(|property| property.name.to_owned());
    let counterexample = violation.as_ref().map(|name| Counterexample {
        config,
        property: name.clone(),
        steps: discoveries.remove(name.as_str()).unwrap().into_vec(),
    });
    Check {
        outcome: if violation.is_none() {
            Outcome::Pass
        } else {
            Outcome::Fail
        },
        completed: checker.is_done(),
        distinct_states: checker.unique_state_count(),
        generated_states: checker.state_count(),
        temporal_checked: checker.is_done(),
        checked_properties: properties
            .iter()
            .map(|property| property.name.to_owned())
            .collect(),
        violation,
        counterexample_states: counterexample.as_ref().map_or(0, |path| path.steps.len()),
        failed_event: None,
        counterexample,
        detail: None,
        evidence: None,
    }
}

pub(super) fn check_trace(config: Config, trace: &ProcessTrace) -> Check {
    let model = Lifecycle::new(config);
    let mut state = model.initial();
    let properties = model.properties();
    let mut check = Check::empty(Outcome::Pass);
    check.completed = true;
    check.generated_states = 1;
    check.distinct_states = 1;
    check.checked_properties = properties
        .iter()
        .map(|property| property.name.to_owned())
        .collect();
    for (index, event) in trace.events.iter().enumerate() {
        let Some(next) = model.step(&state, Action::from_event(event)) else {
            check.outcome = Outcome::Fail;
            check.violation = Some("TraceComplete".into());
            check.failed_event = Some(index);
            check.counterexample_states = index + 1;
            check.detail = Some(
                format!("The event at index {index} is not an allowed lifecycle transition."),
            );
            return check;
        };
        state = next;
        check.generated_states = index + 2;
        check.distinct_states = index + 2;
        for property in &properties {
            if matches!(property.expectation, Expectation::Always)
                && !(property.condition)(&model, &state)
            {
                check.outcome = Outcome::Fail;
                check.violation = Some(property.name.into());
                check.failed_event = Some(index);
                check.counterexample_states = index + 2;
                return check;
            }
        }
    }
    if state.complete() {
        check.temporal_checked = true;
    } else {
        check.outcome = Outcome::Fail;
        check.violation = Some("TraceComplete".into());
        check.counterexample_states = trace.events.len() + 1;
        check.detail = Some("The trace ends before the lifecycle return.".into());
    }
    check
}

fn replay(config: Config, saved: Counterexample) -> Result<Check> {
    ensure!(
        config == saved.config,
        "The saved counterexample configuration differs"
    );
    ensure!(
        !saved.steps.is_empty(),
        "The saved counterexample has no states"
    );
    let model = Lifecycle::new(config);
    let mut state = model.initial();
    for (index, (recorded, action)) in saved.steps.iter().enumerate() {
        ensure!(
            *recorded == state,
            "The saved counterexample state differs at step {index}"
        );
        match action {
            Some(action) => {
                ensure!(
                    index + 1 < saved.steps.len(),
                    "The final counterexample state has an action"
                );
                state = model
                    .step(&state, *action)
                    .context("The saved counterexample action is invalid")?;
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
        .context("The saved counterexample property is unknown")?;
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
        "The saved counterexample does not reproduce its property failure"
    );
    let mut check = Check::empty(Outcome::Fail);
    check.completed = true;
    check.generated_states = saved.steps.len();
    check.distinct_states = saved.steps.len();
    check.temporal_checked = matches!(property.expectation, Expectation::Eventually);
    check.checked_properties.push(saved.property.clone());
    check.violation = Some(saved.property.clone());
    check.counterexample_states = saved.steps.len();
    check.counterexample = Some(saved);
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_failure() -> (Config, Counterexample) {
        let config = Config {
            capture_stdout: true,
            budget_enabled: true,
            repeat_termination: true,
        };
        let check = check_model(config);
        assert_eq!(check.violation.as_deref(), Some("AtMostOneSignal"));
        (config, check.counterexample.unwrap())
    }

    #[test]
    fn saved_counterexample_reproduces_the_failed_property() {
        let (config, saved) = saved_failure();
        let check = replay(config, saved).unwrap();
        assert_eq!(check.outcome, Outcome::Fail);
        assert_eq!(check.violation.as_deref(), Some("AtMostOneSignal"));
    }

    #[test]
    fn replay_rejects_a_changed_intermediate_state() {
        let (config, mut saved) = saved_failure();
        saved.steps[1].0 = saved.steps[0].0;
        assert!(replay(config, saved).is_err());
    }

    #[test]
    fn replay_rejects_a_property_that_does_not_fail() {
        let (config, mut saved) = saved_failure();
        saved.property = "TypeOK".into();
        assert!(replay(config, saved).is_err());
    }
}

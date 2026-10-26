//! Run Stateright and acceptance trace checks through bounded Rust workers.

use super::model::{Action, Config, Protocol, State};
use super::{Artifact, TraceCheck, WorkerOptions, artifact, read_trace, validate_trace};
use crate::process::ProcessStatus;
use crate::validation::{Outcome, Session};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use stateright::{Checker, HasDiscoveries, Model};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Counterexample {
    config: Config,
    pub(super) property: String,
    steps: Vec<(State, Option<Action>)>,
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
    evidence: Option<Evidence>,
}

impl Check {
    fn empty(outcome: Outcome) -> Self {
        Self {
            outcome,
            completed: false,
            distinct_states: 0,
            generated_states: 0,
            properties: Vec::new(),
            counterexample: None,
            trace: None,
            evidence: None,
        }
    }
}

pub(super) fn check(
    session: &mut Session,
    label: &str,
    unsafe_control: bool,
    trace: Option<&Path>,
) -> Result<Check> {
    let directory = session.root.join("cases").join(label);
    fs::create_dir_all(&directory)?;
    let result_path = directory.join("result.json");
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("__repair-protocol-check")
        .arg("--out")
        .arg(&result_path);
    if unsafe_control {
        command.arg("--unsafe-control");
    }
    if let Some(trace) = trace {
        command.arg("--trace").arg(trace);
    }
    let archive = session.command_archive(label, &command)?;
    let output = session.capture(&mut command, &archive, None)?;
    let mut check = match output.status {
        ProcessStatus::Timeout => Check::empty(Outcome::Timeout),
        ProcessStatus::StorageLimit => Check::empty(Outcome::StorageLimit),
        ProcessStatus::Success | ProcessStatus::Failure => {
            ensure!(
                matches!(output.exit_code, Some(0 | 1)),
                "The repair protocol worker failed: {}",
                output.stderr
            );
            let check: Check = serde_json::from_slice(
                &fs::read(&result_path).context("Read the repair protocol worker result")?,
            )?;
            ensure!(
                check.completed,
                "The repair protocol worker did not finish its check"
            );
            ensure!(
                matches!(check.outcome, Outcome::Pass | Outcome::Fail)
                    && (output.exit_code == Some(0)) == (check.outcome == Outcome::Pass),
                "The repair protocol worker status differs from its result"
            );
            check
        }
    };
    check.evidence = Some(Evidence {
        command: artifact(&archive.join("command.json"))?,
        process: artifact(&archive.join("process.json"))?,
        result: if result_path.is_file() {
            Some(artifact(&result_path)?)
        } else {
            None
        },
    });
    Ok(check)
}

pub(super) fn worker(options: WorkerOptions) -> Result<bool> {
    let check = if let Some(path) = options.trace {
        let trace = read_trace(&path)?;
        let checked = validate_trace(&trace)?;
        let mut check = Check::empty(if checked.valid {
            Outcome::Pass
        } else {
            Outcome::Fail
        });
        check.completed = true;
        check.trace = Some(checked);
        check
    } else {
        let config = Config {
            allow_unsafe_acceptance: options.unsafe_control,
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
            evidence: None,
        }
    };
    let mut file = fs::File::create(options.out)?;
    serde_json::to_writer_pretty(&mut file, &check)?;
    file.sync_all()?;
    Ok(check.outcome == Outcome::Pass)
}

//! A finite protocol for process events, not a proof of all Rust or OS behavior.
//!
//! OS operations must return without errors. Time, output bytes, and descendants
//! remain abstract. Partial error traces do not represent successful completion.
//! Each transition increases a bounded rank. Rank and weak fairness exclude an
//! infinite pause before an enabled event. Done has no successor or self-step.

use crate::process::{ProcessEvent, ProcessStatus, StopCause};
use serde::{Deserialize, Serialize};
use stateright::{Model, Property};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub capture_stdout: bool,
    pub budget_enabled: bool,
    pub repeat_termination: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Precheck,
    Spawn,
    Poll,
    NaturalReap,
    StorageStop,
    StopTerminate,
    StopReap,
    StopDrain,
    StopDrainStderr,
    StopDrainDone,
    FinalCheck,
    FinalTerminate,
    SelectResult,
    Cleanup,
    CleanupFinish,
    BlockedReturn,
    Return,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Success,
    Failure,
    Timeout,
    StorageLimit,
}

impl Status {
    fn from_process(status: &ProcessStatus) -> Self {
        match status {
            ProcessStatus::Success => Self::Success,
            ProcessStatus::Failure => Self::Failure,
            ProcessStatus::Timeout => Self::Timeout,
            ProcessStatus::StorageLimit => Self::StorageLimit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Cause {
    Timeout,
    StorageLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    phase: Phase,
    spawned: bool,
    stdout_closed: bool,
    stderr_closed: bool,
    reaped: bool,
    exit_success: bool,
    storage_seen: bool,
    stop_cause: Option<Cause>,
    signal_count: u8,
    result: Option<Status>,
}

impl State {
    pub(super) fn complete(&self) -> bool {
        self.phase == Phase::Done
    }

    fn natural_completion(&self) -> bool {
        self.reaped && self.stdout_closed && self.stderr_closed
    }

    fn expected_result(&self) -> Status {
        if self.storage_seen {
            Status::StorageLimit
        } else if self.stop_cause == Some(Cause::Timeout) {
            Status::Timeout
        } else if self.exit_success {
            Status::Success
        } else {
            Status::Failure
        }
    }

    // Events that stay in one phase set at least one new flag.
    // Four slots per phase prevent a later phase from reducing the rank.
    // The maximum rank is 4 * Done + 3 = 71.
    fn rank(&self) -> u8 {
        self.phase as u8 * 4
            + u8::from(self.stdout_closed)
            + u8::from(self.stderr_closed)
            + u8::from(self.reaped)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    PrecheckPassed {},
    PrecheckBlocked {},
    Spawned {},
    StdoutClosed {},
    StderrClosed {},
    Reaped { success: bool },
    StorageObserved {},
    Stop { cause: Cause },
    GroupCleanupRequested {},
    TerminationRequested {},
    ExecutionFinished {},
    FinalStorageChecked { exceeded: bool },
    ResultSelected { status: Status },
    CleanupFinished {},
    Returned { status: Status },
}

impl Action {
    const ALL: [Self; 24] = [
        Self::PrecheckPassed {},
        Self::PrecheckBlocked {},
        Self::Spawned {},
        Self::StdoutClosed {},
        Self::StderrClosed {},
        Self::Reaped { success: false },
        Self::Reaped { success: true },
        Self::StorageObserved {},
        Self::Stop {
            cause: Cause::Timeout,
        },
        Self::Stop {
            cause: Cause::StorageLimit,
        },
        Self::GroupCleanupRequested {},
        Self::TerminationRequested {},
        Self::ExecutionFinished {},
        Self::FinalStorageChecked { exceeded: false },
        Self::FinalStorageChecked { exceeded: true },
        Self::ResultSelected {
            status: Status::Success,
        },
        Self::ResultSelected {
            status: Status::Failure,
        },
        Self::ResultSelected {
            status: Status::Timeout,
        },
        Self::ResultSelected {
            status: Status::StorageLimit,
        },
        Self::CleanupFinished {},
        Self::Returned {
            status: Status::Success,
        },
        Self::Returned {
            status: Status::Failure,
        },
        Self::Returned {
            status: Status::Timeout,
        },
        Self::Returned {
            status: Status::StorageLimit,
        },
    ];

    pub(super) fn from_event(event: &ProcessEvent) -> Self {
        match event {
            ProcessEvent::PrecheckPassed {} => Self::PrecheckPassed {},
            ProcessEvent::PrecheckBlocked {} => Self::PrecheckBlocked {},
            ProcessEvent::Spawned {} => Self::Spawned {},
            ProcessEvent::StdoutClosed {} => Self::StdoutClosed {},
            ProcessEvent::StderrClosed {} => Self::StderrClosed {},
            ProcessEvent::Reaped { success } => Self::Reaped { success: *success },
            ProcessEvent::StorageObserved {} => Self::StorageObserved {},
            ProcessEvent::Stop { cause } => Self::Stop {
                cause: match cause {
                    StopCause::Timeout => Cause::Timeout,
                    StopCause::StorageLimit => Cause::StorageLimit,
                },
            },
            ProcessEvent::GroupCleanupRequested {} => Self::GroupCleanupRequested {},
            ProcessEvent::TerminationRequested {} => Self::TerminationRequested {},
            ProcessEvent::ExecutionFinished {} => Self::ExecutionFinished {},
            ProcessEvent::FinalStorageChecked { exceeded } => Self::FinalStorageChecked {
                exceeded: *exceeded,
            },
            ProcessEvent::ResultSelected { status } => Self::ResultSelected {
                status: Status::from_process(status),
            },
            ProcessEvent::CleanupFinished {} => Self::CleanupFinished {},
            ProcessEvent::Returned { status } => Self::Returned {
                status: Status::from_process(status),
            },
        }
    }
}

pub(super) struct Lifecycle {
    config: Config,
}

impl Lifecycle {
    pub(super) fn new(config: Config) -> Self {
        Self { config }
    }

    pub(super) fn initial(&self) -> State {
        State {
            phase: Phase::Precheck,
            spawned: false,
            stdout_closed: !self.config.capture_stdout,
            stderr_closed: false,
            reaped: false,
            exit_success: false,
            storage_seen: false,
            stop_cause: None,
            signal_count: 0,
            result: None,
        }
    }

    pub(super) fn step(&self, state: &State, action: Action) -> Option<State> {
        let mut next = *state;
        match action {
            Action::PrecheckPassed {} if state.phase == Phase::Precheck => {
                next.phase = Phase::Spawn;
            }
            Action::PrecheckBlocked {}
                if state.phase == Phase::Precheck && self.config.budget_enabled =>
            {
                next.phase = Phase::BlockedReturn;
                next.storage_seen = true;
                next.result = Some(Status::StorageLimit);
            }
            Action::Spawned {} if state.phase == Phase::Spawn => {
                next.phase = Phase::Poll;
                next.spawned = true;
            }
            Action::StdoutClosed {}
                if matches!(state.phase, Phase::Poll | Phase::StopDrain)
                    && self.config.capture_stdout
                    && !state.stdout_closed =>
            {
                next.stdout_closed = true;
                if state.phase == Phase::StopDrain {
                    next.phase = Phase::StopDrainStderr;
                }
            }
            Action::StderrClosed {}
                if matches!(
                    state.phase,
                    Phase::Poll | Phase::StopDrain | Phase::StopDrainStderr
                ) && !state.stderr_closed =>
            {
                next.stderr_closed = true;
                if state.phase != Phase::Poll {
                    next.phase = Phase::StopDrainDone;
                }
            }
            Action::GroupCleanupRequested {}
                if state.phase == Phase::Poll
                    && state.stdout_closed
                    && state.stderr_closed
                    && !state.reaped
                    && state.signal_count == 0 =>
            {
                next.phase = Phase::NaturalReap;
                next.signal_count = 1;
            }
            Action::Reaped { success }
                if matches!(state.phase, Phase::NaturalReap | Phase::StopReap) && !state.reaped =>
            {
                next.reaped = true;
                next.exit_success = success;
                if state.phase == Phase::StopReap {
                    next.phase = Phase::StopDrain;
                }
            }
            Action::StorageObserved {}
                if state.phase == Phase::Poll
                    && self.config.budget_enabled
                    && !state.storage_seen =>
            {
                next.phase = Phase::StorageStop;
                next.storage_seen = true;
            }
            Action::Stop {
                cause: Cause::StorageLimit,
            } if state.phase == Phase::StorageStop => {
                next.stop_cause = Some(Cause::StorageLimit);
                next.phase = Phase::StopTerminate;
            }
            Action::Stop {
                cause: Cause::Timeout,
            } if state.phase == Phase::Poll
                && !state.reaped
                && !state.storage_seen =>
            {
                next.stop_cause = Some(Cause::Timeout);
                next.phase = Phase::StopTerminate;
            }
            Action::TerminationRequested {}
                if matches!(
                    state.phase,
                    Phase::StopTerminate | Phase::FinalTerminate | Phase::Cleanup
                ) && (state.signal_count == 0 || self.config.repeat_termination)
                    && state.signal_count < 3 =>
            {
                next.signal_count += 1;
                next.phase = match state.phase {
                    Phase::StopTerminate if state.reaped => Phase::StopDrain,
                    Phase::StopTerminate => Phase::StopReap,
                    Phase::FinalTerminate => Phase::SelectResult,
                    Phase::Cleanup => Phase::CleanupFinish,
                    _ => unreachable!(),
                };
            }
            Action::ExecutionFinished {}
                if (state.phase == Phase::NaturalReap
                    && state.natural_completion()
                    && !state.storage_seen)
                    || (matches!(
                        state.phase,
                        Phase::StopDrain | Phase::StopDrainStderr | Phase::StopDrainDone
                    ) && state.reaped) =>
            {
                next.phase = Phase::FinalCheck;
            }
            Action::FinalStorageChecked { exceeded }
                if state.phase == Phase::FinalCheck
                    && (!exceeded || self.config.budget_enabled) =>
            {
                next.storage_seen |= exceeded;
                next.phase =
                    if exceeded && (state.signal_count == 0 || self.config.repeat_termination) {
                        Phase::FinalTerminate
                    } else {
                        Phase::SelectResult
                    };
            }
            Action::ResultSelected { status }
                if state.phase == Phase::SelectResult
                    && state.reaped
                    && status == state.expected_result() =>
            {
                next.result = Some(status);
                next.phase = Phase::Cleanup;
            }
            Action::CleanupFinished {}
                if state.phase == Phase::CleanupFinish
                    || (state.phase == Phase::Cleanup
                        && state.signal_count > 0
                        && !self.config.repeat_termination) =>
            {
                next.phase = Phase::Return;
            }
            Action::Returned { status }
                if matches!(state.phase, Phase::Return | Phase::BlockedReturn)
                    && state.result == Some(status) =>
            {
                next.phase = Phase::Done;
            }
            _ => return None,
        }
        assert!(
            next.rank() > state.rank(),
            "lifecycle transition must increase its finite rank: {state:?} {action:?} {next:?}"
        );
        Some(next)
    }
}

impl Model for Lifecycle {
    type State = State;
    type Action = Action;

    fn init_states(&self) -> Vec<State> {
        vec![self.initial()]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        // The shared step function owns all guards. Reuse the supplied vector.
        for action in Action::ALL {
            if self.step(state, action).is_some() {
                actions.push(action);
            }
        }
    }

    fn next_state(&self, state: &State, action: Action) -> Option<State> {
        self.step(state, action)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("TypeOK", |model, state| {
                // Enums and booleans encode the other finite type constraints.
                state.signal_count <= 3
                    && (model.config.capture_stdout || state.stdout_closed)
                    && (model.config.budget_enabled || !state.storage_seen)
            }),
            Property::<Self>::always("AtMostOneSignal", |_, state| state.signal_count <= 1),
            Property::<Self>::always("ReapedBeforeResult", |_, state| {
                !state.spawned || state.result.is_none() || state.reaped
            }),
            Property::<Self>::always("StoragePrecedence", |_, state| {
                !state.storage_seen
                    || state.result.is_none()
                    || state.result == Some(Status::StorageLimit)
            }),
            Property::<Self>::always("ResultMeaningful", |_, state| {
                (state.result.is_none() || state.result == Some(state.expected_result()))
                    && (!state.complete() || state.result.is_some())
                    && (state.spawned
                        || state.result.is_none()
                        || (state.storage_seen
                            && state.result == Some(Status::StorageLimit)
                            && state.signal_count == 0))
            }),
            Property::<Self>::eventually("EventuallyReturns", |_, state| state.complete()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(capture_stdout: bool, budget_enabled: bool, repeat_termination: bool) -> Lifecycle {
        Lifecycle::new(Config {
            capture_stdout,
            budget_enabled,
            repeat_termination,
        })
    }

    fn advance(model: &Lifecycle, actions: &[Action]) -> State {
        actions.iter().fold(model.initial(), |state, action| {
            model.step(&state, *action).expect("event must be enabled")
        })
    }

    #[cfg(unix)]
    #[test]
    fn native_trace_cleans_group_before_reaping() {
        use std::{process::Command, time::Duration};

        let mut command = Command::new("/bin/sh");
        command.args(["-c", "exit 0"]);
        let (result, trace) = crate::process::run_command_traced(
            &mut command,
            Duration::from_secs(5),
            None,
            None,
        );
        assert_eq!(result.unwrap().status, ProcessStatus::Success);
        let report = super::super::validate_runtime_trace(&trace).unwrap();
        assert!(report.complete);
    }

    fn timeout_prefix() -> [Action; 6] {
        [
            Action::PrecheckPassed {},
            Action::Spawned {},
            Action::Stop {
                cause: Cause::Timeout,
            },
            Action::TerminationRequested {},
            Action::Reaped { success: false },
            Action::ExecutionFinished {},
        ]
    }

    #[test]
    fn stop_can_finish_with_open_pipes_but_poll_cannot() {
        let model = model(true, false, false);
        let poll = advance(&model, &[Action::PrecheckPassed {}, Action::Spawned {}]);
        assert!(model.step(&poll, Action::GroupCleanupRequested {}).is_none());
        assert!(model.step(&poll, Action::Reaped { success: true }).is_none());
        assert!(model.step(&poll, Action::ExecutionFinished {}).is_none());
        let stopped = advance(&model, &timeout_prefix());
        assert_eq!(stopped.phase, Phase::FinalCheck);
        assert!(!stopped.stdout_closed);
        assert!(!stopped.stderr_closed);
    }

    #[test]
    fn final_storage_overrides_timeout_without_another_signal() {
        let model = model(true, true, false);
        let mut state = advance(&model, &timeout_prefix());
        for action in [
            Action::FinalStorageChecked { exceeded: true },
            Action::ResultSelected {
                status: Status::StorageLimit,
            },
            Action::CleanupFinished {},
            Action::Returned {
                status: Status::StorageLimit,
            },
        ] {
            state = model.step(&state, action).expect("event must be enabled");
        }
        assert!(state.complete());
        assert_eq!(state.signal_count, 1);
        for property in model.properties() {
            assert!((property.condition)(&model, &state), "{}", property.name);
        }
        let mut actions = Vec::new();
        model.actions(&state, &mut actions);
        assert!(actions.is_empty());
    }

    #[test]
    fn repeat_control_exposes_multiple_signals_and_can_still_return() {
        let model = model(true, true, true);
        let mut state = advance(&model, &timeout_prefix());
        state = model
            .step(&state, Action::FinalStorageChecked { exceeded: true })
            .unwrap();
        state = model.step(&state, Action::TerminationRequested {}).unwrap();
        assert_eq!(state.signal_count, 2);
        assert!(!(model.property("AtMostOneSignal").condition)(
            &model, &state
        ));
        for action in [
            Action::ResultSelected {
                status: Status::StorageLimit,
            },
            Action::TerminationRequested {},
            Action::CleanupFinished {},
            Action::Returned {
                status: Status::StorageLimit,
            },
        ] {
            state = model.step(&state, action).expect("event must be enabled");
        }
        assert_eq!(state.signal_count, 3);
        assert!(state.complete());
    }

    #[test]
    fn configuration_disables_only_unavailable_observations() {
        let model = model(false, false, false);
        assert!(
            model
                .step(&model.initial(), Action::PrecheckBlocked {})
                .is_none()
        );
        let poll = advance(&model, &[Action::PrecheckPassed {}, Action::Spawned {}]);
        assert!(model.step(&poll, Action::StdoutClosed {}).is_none());
        assert!(model.step(&poll, Action::StorageObserved {}).is_none());
        let checked = advance(
            &model,
            &[
                Action::PrecheckPassed {},
                Action::Spawned {},
                Action::StderrClosed {},
                Action::GroupCleanupRequested {},
                Action::Reaped { success: true },
                Action::ExecutionFinished {},
            ],
        );
        assert!(
            model
                .step(&checked, Action::FinalStorageChecked { exceeded: true })
                .is_none()
        );
        assert!(
            model
                .step(&checked, Action::FinalStorageChecked { exceeded: false })
                .is_some()
        );
    }
}

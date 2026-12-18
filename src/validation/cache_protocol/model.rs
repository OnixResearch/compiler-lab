//! Check publication and reuse decisions, not upstream compiler cache internals.

use serde::{Deserialize, Serialize};
use stateright::{Model, Property};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub requests: u16,
    pub needs_execution: bool,
    pub allow_stale_reuse: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    Pass,
    Fail,
    Timeout,
    StorageLimit,
    Unavailable,
    CheckerError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Begin {
        cache_available: bool,
        cache_matches: bool,
    },
    Lookup {
        reuse: bool,
    },
    Build {
        verdict: Verdict,
        compiler_verified: bool,
    },
    Bind {
        inputs_match: bool,
        artifact_match: bool,
        epoch_match: bool,
    },
    Execute {
        matches: bool,
    },
    Publish {},
    Report {
        success: bool,
    },
    Next {},
    Restart {},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Start,
    Lookup,
    Build,
    Bind,
    Execute,
    Publish,
    Report,
    Reported,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Origin {
    None,
    Build,
    Cache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct State {
    phase: Phase,
    request: u16,
    cache_published: bool,
    cache_available: bool,
    cache_matches: bool,
    origin: Origin,
    build: Option<Verdict>,
    compiler_verified: bool,
    inputs_match: bool,
    artifact_match: bool,
    epoch_match: bool,
    execution_match: bool,
    restarted: bool,
    published: bool,
    reported_success: bool,
}

impl State {
    pub(crate) fn between_requests(&self) -> bool {
        matches!(self.phase, Phase::Start | Phase::Done)
    }
    pub(crate) fn complete(&self) -> bool {
        self.phase == Phase::Done
    }

    fn rank(&self) -> u32 {
        u32::from(self.request) * 32 + self.phase as u32 * 2 + u32::from(self.restarted)
    }

    fn active(&self) -> bool {
        !matches!(self.phase, Phase::Start | Phase::Reported | Phase::Done)
    }

    fn native_or_reuse(&self) -> bool {
        match self.origin {
            Origin::Build => self.build == Some(Verdict::Pass) && self.compiler_verified,
            Origin::Cache => self.cache_available && self.cache_matches,
            Origin::None => false,
        }
    }
}

pub(crate) struct Protocol {
    config: Config,
}

impl Protocol {
    pub(crate) fn new(config: Config) -> Self {
        assert!((1..=255).contains(&config.requests));
        Self { config }
    }

    pub(crate) fn initial(&self) -> State {
        State {
            phase: Phase::Start,
            request: 0,
            cache_published: false,
            cache_available: false,
            cache_matches: false,
            origin: Origin::None,
            build: None,
            compiler_verified: false,
            inputs_match: false,
            artifact_match: false,
            epoch_match: true,
            execution_match: false,
            restarted: false,
            published: false,
            reported_success: false,
        }
    }

    fn eligible(&self, state: &State) -> bool {
        let stale_control =
            self.config.allow_stale_reuse && state.origin == Origin::Cache && state.cache_available;
        (state.native_or_reuse() || stale_control)
            && (state.inputs_match || stale_control)
            && state.artifact_match
            && state.epoch_match
            && (!self.config.needs_execution || state.execution_match)
    }

    pub(crate) fn step(&self, state: &State, action: &Action) -> Option<State> {
        let mut next = *state;
        match *action {
            Action::Begin {
                cache_available,
                cache_matches,
            } if state.phase == Phase::Start
                && (!cache_available || state.cache_published)
                && (!cache_matches || cache_available) =>
            {
                next = self.initial();
                next.request = state.request;
                next.cache_published = cache_available;
                next.cache_available = cache_available;
                next.cache_matches = cache_matches;
                next.phase = Phase::Lookup;
            }
            Action::Lookup { reuse } if state.phase == Phase::Lookup => {
                if reuse {
                    if !state.cache_available
                        || (!state.cache_matches && !self.config.allow_stale_reuse)
                    {
                        return None;
                    }
                    next.origin = Origin::Cache;
                    next.phase = Phase::Bind;
                } else {
                    next.origin = Origin::Build;
                    next.phase = Phase::Build;
                }
            }
            Action::Build {
                verdict,
                compiler_verified,
            } if state.phase == Phase::Build => {
                next.build = Some(verdict);
                next.compiler_verified = compiler_verified;
                next.phase = if verdict == Verdict::Pass && compiler_verified {
                    Phase::Bind
                } else {
                    Phase::Report
                };
            }
            Action::Bind {
                inputs_match,
                artifact_match,
                epoch_match,
            } if state.phase == Phase::Bind => {
                next.inputs_match =
                    inputs_match && (state.origin != Origin::Cache || state.cache_matches);
                next.artifact_match = artifact_match;
                next.epoch_match &= epoch_match;
                let inputs_ok = next.inputs_match
                    || (self.config.allow_stale_reuse && state.origin == Origin::Cache);
                next.phase = if !inputs_ok || !artifact_match || !next.epoch_match {
                    Phase::Report
                } else if self.config.needs_execution {
                    Phase::Execute
                } else {
                    Phase::Publish
                };
            }
            Action::Execute { matches } if state.phase == Phase::Execute => {
                next.execution_match = matches;
                next.phase = if matches {
                    Phase::Publish
                } else {
                    Phase::Report
                };
            }
            Action::Publish {} if state.phase == Phase::Publish && self.eligible(state) => {
                next.published = true;
                next.cache_published = true;
                next.phase = Phase::Report;
            }
            Action::Report { success } if state.active() => {
                if success
                    && !(state.phase == Phase::Report && state.published && self.eligible(state))
                {
                    return None;
                }
                next.reported_success = success;
                next.phase = Phase::Reported;
            }
            Action::Next {} if state.phase == Phase::Reported => {
                next.request += 1;
                next.phase = if next.request == self.config.requests {
                    Phase::Done
                } else {
                    Phase::Start
                };
            }
            Action::Restart {} if state.active() && !state.restarted => {
                next.restarted = true;
                next.epoch_match = false;
            }
            _ => return None,
        }
        assert!(
            next.rank() > state.rank(),
            "The cache protocol rank must increase"
        );
        Some(next)
    }
}

impl Model for Protocol {
    type State = State;
    type Action = Action;

    fn init_states(&self) -> Vec<State> {
        vec![self.initial()]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        let mut emit = |action| {
            if self.step(state, &action).is_some() {
                actions.push(action);
            }
        };
        match state.phase {
            Phase::Start => {
                emit(Action::Begin {
                    cache_available: false,
                    cache_matches: false,
                });
                emit(Action::Begin {
                    cache_available: true,
                    cache_matches: false,
                });
                emit(Action::Begin {
                    cache_available: true,
                    cache_matches: true,
                });
            }
            Phase::Lookup => {
                emit(Action::Lookup { reuse: false });
                emit(Action::Lookup { reuse: true });
            }
            Phase::Build => {
                for verdict in [
                    Verdict::Pass,
                    Verdict::Fail,
                    Verdict::Timeout,
                    Verdict::StorageLimit,
                    Verdict::Unavailable,
                    Verdict::CheckerError,
                ] {
                    for compiler_verified in [false, true] {
                        emit(Action::Build {
                            verdict,
                            compiler_verified,
                        });
                    }
                }
            }
            Phase::Bind => {
                for inputs_match in [false, true] {
                    for artifact_match in [false, true] {
                        for epoch_match in [false, true] {
                            emit(Action::Bind {
                                inputs_match,
                                artifact_match,
                                epoch_match,
                            });
                        }
                    }
                }
            }
            Phase::Execute => {
                emit(Action::Execute { matches: false });
                emit(Action::Execute { matches: true });
            }
            Phase::Publish => emit(Action::Publish {}),
            Phase::Report => emit(Action::Report { success: true }),
            Phase::Reported => emit(Action::Next {}),
            Phase::Done => {}
        }
        if state.active() {
            emit(Action::Report { success: false });
            emit(Action::Restart {});
        }
    }

    fn next_state(&self, state: &State, action: Action) -> Option<State> {
        self.step(state, &action)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("SuccessfulResultMatchesInputs", |_, state| {
                !state.reported_success || state.inputs_match
            }),
            Property::<Self>::always("SuccessRequiresBuildOrValidReuse", |_, state| {
                !state.reported_success || state.native_or_reuse()
            }),
            Property::<Self>::always("SuccessRequiresArtifactIdentity", |_, state| {
                !state.reported_success || state.artifact_match
            }),
            Property::<Self>::always("SuccessRequiresCurrentEpoch", |_, state| {
                !state.reported_success || state.epoch_match
            }),
            Property::<Self>::always("SuccessRequiresRuntimeComparison", |model, state| {
                !state.reported_success || !model.config.needs_execution || state.execution_match
            }),
            Property::<Self>::always("FailedBuildCannotPublish", |_, state| {
                !state.published
                    || state.origin == Origin::Cache
                    || (state.build == Some(Verdict::Pass) && state.compiler_verified)
            }),
            Property::<Self>::eventually("EventuallyReports", |_, state| state.complete()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn publish(model: &Protocol, mut state: State) -> State {
        for action in [
            Action::Begin {
                cache_available: false,
                cache_matches: false,
            },
            Action::Lookup { reuse: false },
            Action::Build {
                verdict: Verdict::Pass,
                compiler_verified: true,
            },
            Action::Bind {
                inputs_match: true,
                artifact_match: true,
                epoch_match: true,
            },
            Action::Publish {},
            Action::Report { success: true },
            Action::Next {},
        ] {
            state = model.step(&state, &action).unwrap();
        }
        state
    }

    fn model() -> Protocol {
        Protocol::new(Config {
            requests: 2,
            needs_execution: false,
            allow_stale_reuse: false,
        })
    }

    #[test]
    fn stale_cache_cannot_supply_a_new_request() {
        let model = model();
        let state = publish(&model, model.initial());
        let stale = model
            .step(
                &state,
                &Action::Begin {
                    cache_available: true,
                    cache_matches: false,
                },
            )
            .unwrap();
        assert!(
            model
                .step(&stale, &Action::Lookup { reuse: true })
                .is_none()
        );
        let valid = model
            .step(
                &state,
                &Action::Begin {
                    cache_available: true,
                    cache_matches: true,
                },
            )
            .unwrap();
        assert!(
            model
                .step(&valid, &Action::Lookup { reuse: true })
                .is_some()
        );
    }

    #[test]
    fn failed_build_cannot_use_an_old_success_as_its_result() {
        let model = model();
        let mut state = publish(&model, model.initial());
        for action in [
            Action::Begin {
                cache_available: true,
                cache_matches: true,
            },
            Action::Lookup { reuse: false },
            Action::Build {
                verdict: Verdict::Fail,
                compiler_verified: false,
            },
        ] {
            state = model.step(&state, &action).unwrap();
        }
        assert!(
            model
                .step(&state, &Action::Lookup { reuse: true })
                .is_none()
        );
        assert!(model.step(&state, &Action::Publish {}).is_none());
        assert!(
            model
                .step(&state, &Action::Report { success: true })
                .is_none()
        );
        assert!(
            model
                .step(&state, &Action::Report { success: false })
                .is_some()
        );
    }

    #[test]
    fn a_later_bind_cannot_clear_a_mid_request_restart() {
        let model = model();
        let mut state = model.initial();
        for action in [
            Action::Begin {
                cache_available: false,
                cache_matches: false,
            },
            Action::Lookup { reuse: false },
            Action::Build {
                verdict: Verdict::Pass,
                compiler_verified: true,
            },
            Action::Restart {},
            Action::Bind {
                inputs_match: true,
                artifact_match: true,
                epoch_match: true,
            },
        ] {
            state = model.step(&state, &action).unwrap();
        }
        assert!(model.step(&state, &Action::Publish {}).is_none());
        assert!(
            model
                .step(&state, &Action::Report { success: true })
                .is_none()
        );
        assert!(model.step(&state, &Action::Restart {}).is_none());
        state = model
            .step(&state, &Action::Report { success: false })
            .unwrap();
        assert!(
            model
                .step(
                    &state,
                    &Action::Begin {
                        cache_available: false,
                        cache_matches: false,
                    }
                )
                .is_none()
        );
    }
}

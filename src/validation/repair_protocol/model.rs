//! A finite acceptance protocol for recorded repair checks.
//!
//! Identity flags represent comparisons of candidate, source, and checker hashes.
//! The protocol does not execute a verifier or prove its implementation correct.
//! Every transition increases a bounded rank. Terminal states have no successor.
//! EventuallyDecides applies only to this finite, acyclic abstraction.

use serde::{Deserialize, Serialize};
use stateright::{Model, Property};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub allow_unsafe_acceptance: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    Pass,
    Fail,
    Unknown,
    Unsupported,
    Timeout,
    StorageLimit,
    CheckerError,
}

impl Verdict {
    pub(crate) const ALL: [Self; 7] = [
        Self::Pass,
        Self::Fail,
        Self::Unknown,
        Self::Unsupported,
        Self::Timeout,
        Self::StorageLimit,
        Self::CheckerError,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    FrozenClaims {
        matched: bool,
    },
    Executable {
        matched: bool,
    },
    SourceBound {
        matched: bool,
    },
    Verus {
        verdict: Verdict,
        identity_matches: bool,
    },
    Lean {
        verdict: Verdict,
        identity_matches: bool,
    },
    Audit {
        verdict: Verdict,
        identity_matches: bool,
    },
    FinalIdentity {
        matched: bool,
    },
    Abort {
        verdict: Verdict,
    },
    Accepted,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    FrozenClaims,
    Executable,
    SourceBound,
    Verus,
    Lean,
    Audit,
    FinalIdentity,
    Decision,
    RejectionOnly,
    Accepted,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct State {
    phase: Phase,
    frozen_claims: bool,
    executable_policy: bool,
    source_bound: bool,
    identities_match: bool,
    verus: Option<Verdict>,
    lean: Option<Verdict>,
    audit: Option<Verdict>,
    final_identity_matched: bool,
}

impl State {
    pub(crate) fn complete(&self) -> bool {
        matches!(self.phase, Phase::Accepted | Phase::Rejected)
    }

    pub(crate) fn accepted(&self) -> bool {
        self.phase == Phase::Accepted
    }

    fn candidate_identity_matches(&self) -> bool {
        self.source_bound
            && self.identities_match
            && self.verus.is_some()
            && self.lean.is_some()
            && self.audit.is_some()
            && self.final_identity_matched
    }

    fn both_verifiers_pass(&self) -> bool {
        self.verus == Some(Verdict::Pass) && self.lean == Some(Verdict::Pass)
    }

    fn acceptance_ready(&self) -> bool {
        self.frozen_claims
            && self.executable_policy
            && self.candidate_identity_matches()
            && self.both_verifiers_pass()
            && self.audit == Some(Verdict::Pass)
    }

    // Every stage advances. Rejection-only and terminal phases follow all stages.
    // The maximum rank is ten, including early rejection and unsafe acceptance.
    fn rank(&self) -> u8 {
        self.phase as u8
    }
}

pub(crate) struct Protocol {
    config: Config,
}

impl Protocol {
    pub(crate) fn new(config: Config) -> Self {
        Self { config }
    }

    pub(crate) fn initial(&self) -> State {
        State {
            phase: Phase::FrozenClaims,
            frozen_claims: false,
            executable_policy: false,
            source_bound: false,
            identities_match: true,
            verus: None,
            lean: None,
            audit: None,
            final_identity_matched: false,
        }
    }

    pub(crate) fn step(&self, state: &State, action: Action) -> Option<State> {
        if state.complete() {
            return None;
        }
        let mut next = *state;
        match action {
            Action::Rejected => next.phase = Phase::Rejected,
            Action::Accepted
                if self.config.allow_unsafe_acceptance
                    || (state.phase == Phase::Decision && state.acceptance_ready()) =>
            {
                next.phase = Phase::Accepted;
            }
            Action::Abort { verdict }
                if verdict != Verdict::Pass && state.phase != Phase::RejectionOnly =>
            {
                next.phase = Phase::RejectionOnly;
            }
            Action::FrozenClaims { matched } if state.phase == Phase::FrozenClaims => {
                next.frozen_claims = matched;
                next.phase = if matched {
                    Phase::Executable
                } else {
                    Phase::RejectionOnly
                };
            }
            Action::Executable { matched } if state.phase == Phase::Executable => {
                next.executable_policy = matched;
                next.phase = if matched {
                    Phase::SourceBound
                } else {
                    Phase::RejectionOnly
                };
            }
            Action::SourceBound { matched } if state.phase == Phase::SourceBound => {
                next.source_bound = matched;
                next.phase = if matched {
                    Phase::Verus
                } else {
                    Phase::RejectionOnly
                };
            }
            Action::Verus {
                verdict,
                identity_matches,
            } if state.phase == Phase::Verus => {
                next.verus = Some(verdict);
                next.identities_match &= identity_matches;
                next.phase = Phase::Lean;
            }
            Action::Lean {
                verdict,
                identity_matches,
            } if state.phase == Phase::Lean => {
                next.lean = Some(verdict);
                next.identities_match &= identity_matches;
                next.phase = if verdict == Verdict::Pass {
                    Phase::Audit
                } else {
                    Phase::FinalIdentity
                };
            }
            Action::Audit {
                verdict,
                identity_matches,
            } if state.phase == Phase::Audit => {
                next.audit = Some(verdict);
                next.identities_match &= identity_matches;
                next.phase = Phase::FinalIdentity;
            }
            Action::FinalIdentity { matched } if state.phase == Phase::FinalIdentity => {
                next.final_identity_matched = matched;
                next.identities_match &= matched;
                next.phase = Phase::Decision;
            }
            _ => return None,
        }
        assert!(
            next.rank() > state.rank(),
            "each transition must increase the finite rank"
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
        if state.complete() {
            return;
        }
        // Reuse the caller's vector. The transition function owns every guard.
        let mut offer = |action| {
            if self.step(state, action).is_some() {
                actions.push(action);
            }
        };
        offer(Action::Rejected);
        offer(Action::Accepted);
        if state.phase != Phase::RejectionOnly {
            for verdict in Verdict::ALL {
                if verdict != Verdict::Pass {
                    offer(Action::Abort { verdict });
                }
            }
        }
        match state.phase {
            Phase::FrozenClaims | Phase::Executable | Phase::SourceBound | Phase::FinalIdentity => {
                for matched in [false, true] {
                    offer(match state.phase {
                        Phase::FrozenClaims => Action::FrozenClaims { matched },
                        Phase::Executable => Action::Executable { matched },
                        Phase::SourceBound => Action::SourceBound { matched },
                        Phase::FinalIdentity => Action::FinalIdentity { matched },
                        _ => unreachable!(),
                    });
                }
            }
            Phase::Verus | Phase::Lean | Phase::Audit => {
                for verdict in Verdict::ALL {
                    for identity_matches in [false, true] {
                        offer(match state.phase {
                            Phase::Verus => Action::Verus {
                                verdict,
                                identity_matches,
                            },
                            Phase::Lean => Action::Lean {
                                verdict,
                                identity_matches,
                            },
                            Phase::Audit => Action::Audit {
                                verdict,
                                identity_matches,
                            },
                            _ => unreachable!(),
                        });
                    }
                }
            }
            Phase::Decision | Phase::RejectionOnly | Phase::Accepted | Phase::Rejected => {}
        }
    }

    fn next_state(&self, state: &State, action: Action) -> Option<State> {
        self.step(state, action)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("AcceptedRequiresFrozenClaims", |_, state| {
                !state.accepted() || state.frozen_claims
            }),
            Property::<Self>::always("AcceptedRequiresExecutablePolicy", |_, state| {
                !state.accepted() || state.executable_policy
            }),
            Property::<Self>::always("AcceptedRequiresCandidateIdentity", |_, state| {
                !state.accepted() || state.candidate_identity_matches()
            }),
            Property::<Self>::always("AcceptedRequiresBothVerifiers", |_, state| {
                !state.accepted() || state.both_verifiers_pass()
            }),
            Property::<Self>::always("AcceptedRequiresAssumptionAudit", |_, state| {
                !state.accepted() || state.audit == Some(Verdict::Pass)
            }),
            Property::<Self>::eventually("EventuallyDecides", |_, state| state.complete()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUCCESS: [Action; 8] = [
        Action::FrozenClaims { matched: true },
        Action::Executable { matched: true },
        Action::SourceBound { matched: true },
        Action::Verus {
            verdict: Verdict::Pass,
            identity_matches: true,
        },
        Action::Lean {
            verdict: Verdict::Pass,
            identity_matches: true,
        },
        Action::Audit {
            verdict: Verdict::Pass,
            identity_matches: true,
        },
        Action::FinalIdentity { matched: true },
        Action::Accepted,
    ];

    fn protocol() -> Protocol {
        Protocol::new(Config {
            allow_unsafe_acceptance: false,
        })
    }

    fn advance(model: &Protocol, actions: &[Action]) -> State {
        actions.iter().fold(model.initial(), |state, action| {
            model
                .step(&state, *action)
                .expect("the event must be enabled")
        })
    }

    fn assert_rejection_only(model: &Protocol, state: &State) {
        let mut actions = Vec::new();
        model.actions(state, &mut actions);
        assert_eq!(actions, vec![Action::Rejected]);
        let rejected = model.step(state, Action::Rejected).unwrap();
        assert!(rejected.complete());
        assert!(!rejected.accepted());
    }

    #[test]
    fn acceptance_needs_each_stage_in_order() {
        let model = protocol();
        let mut state = model.initial();
        for (index, expected) in SUCCESS.iter().enumerate() {
            for (other_index, other) in SUCCESS.iter().enumerate() {
                if other_index != index {
                    assert!(model.step(&state, *other).is_none());
                }
            }
            assert!(!state.complete());
            state = model.step(&state, *expected).unwrap();
        }
        assert!(state.complete());
        assert!(state.accepted());
    }

    #[test]
    fn failed_preconditions_permit_only_rejection() {
        let model = protocol();
        for (index, failure) in [
            Action::FrozenClaims { matched: false },
            Action::Executable { matched: false },
            Action::SourceBound { matched: false },
        ]
        .into_iter()
        .enumerate()
        {
            let state = advance(&model, &SUCCESS[..index]);
            let failed = model.step(&state, failure).unwrap();
            assert_rejection_only(&model, &failed);
        }
    }

    #[test]
    fn non_pass_verdicts_cannot_be_cleared_by_later_passes() {
        let model = protocol();
        let start = advance(&model, &SUCCESS[..3]);
        for verus in Verdict::ALL {
            let after_verus = model
                .step(
                    &start,
                    Action::Verus {
                        verdict: verus,
                        identity_matches: true,
                    },
                )
                .unwrap();
            assert!(model.step(&after_verus, SUCCESS[5]).is_none());
            for lean in Verdict::ALL {
                let after_lean = model
                    .step(
                        &after_verus,
                        Action::Lean {
                            verdict: lean,
                            identity_matches: true,
                        },
                    )
                    .unwrap();
                if lean == Verdict::Pass {
                    assert!(model.step(&after_lean, SUCCESS[6]).is_none());
                    for audit in Verdict::ALL {
                        let after_audit = model
                            .step(
                                &after_lean,
                                Action::Audit {
                                    verdict: audit,
                                    identity_matches: true,
                                },
                            )
                            .unwrap();
                        let decision = model.step(&after_audit, SUCCESS[6]).unwrap();
                        assert_eq!(
                            model.step(&decision, Action::Accepted).is_some(),
                            verus == Verdict::Pass && audit == Verdict::Pass,
                        );
                        assert!(model.step(&decision, Action::Rejected).is_some());
                    }
                } else {
                    assert!(model.step(&after_lean, SUCCESS[5]).is_none());
                    let decision = model.step(&after_lean, SUCCESS[6]).unwrap();
                    assert_eq!(decision.verus, Some(verus));
                    assert_eq!(decision.lean, Some(lean));
                    assert_eq!(decision.audit, None);
                    assert!(model.step(&decision, Action::Accepted).is_none());
                    assert!(model.step(&decision, Action::Rejected).is_some());
                }
            }
        }
    }

    #[test]
    fn identity_failure_persists_through_later_matches() {
        let model = protocol();
        let failures = [
            Action::Verus {
                verdict: Verdict::Pass,
                identity_matches: false,
            },
            Action::Lean {
                verdict: Verdict::Pass,
                identity_matches: false,
            },
            Action::Audit {
                verdict: Verdict::Pass,
                identity_matches: false,
            },
            Action::FinalIdentity { matched: false },
        ];
        for (offset, failure) in failures.into_iter().enumerate() {
            let index = offset + 3;
            let state = advance(&model, &SUCCESS[..index]);
            let mut state = model.step(&state, failure).unwrap();
            assert!(!state.identities_match);
            for action in &SUCCESS[index + 1..7] {
                state = model.step(&state, *action).unwrap();
                assert!(!state.identities_match);
            }
            assert!(model.step(&state, Action::Accepted).is_none());
            assert!(model.step(&state, Action::Rejected).unwrap().complete());
        }
    }

    #[test]
    fn rejection_can_stop_each_stage_and_aborts_require_non_pass() {
        let model = protocol();
        for count in 0..SUCCESS.len() {
            let state = advance(&model, &SUCCESS[..count]);
            assert!(model.step(&state, Action::Rejected).unwrap().complete());
            assert!(
                model
                    .step(
                        &state,
                        Action::Abort {
                            verdict: Verdict::Pass
                        }
                    )
                    .is_none()
            );
            for verdict in Verdict::ALL {
                if verdict != Verdict::Pass {
                    let aborted = model.step(&state, Action::Abort { verdict }).unwrap();
                    assert_rejection_only(&model, &aborted);
                }
            }
        }
    }

    #[test]
    fn decisions_have_no_successor() {
        let model = protocol();
        let accepted = advance(&model, &SUCCESS);
        let rejected = model.step(&model.initial(), Action::Rejected).unwrap();
        for state in [accepted, rejected] {
            let mut actions = Vec::new();
            model.actions(&state, &mut actions);
            assert!(actions.is_empty());
            for action in SUCCESS.into_iter().chain([
                Action::Rejected,
                Action::Abort {
                    verdict: Verdict::CheckerError,
                },
            ]) {
                assert!(model.step(&state, action).is_none());
            }
        }
    }

    #[test]
    fn unsafe_control_accepts_incomplete_and_failed_runs() {
        let model = Protocol::new(Config {
            allow_unsafe_acceptance: true,
        });
        let accepted = model.step(&model.initial(), Action::Accepted).unwrap();
        assert!(accepted.accepted());
        assert!(!accepted.frozen_claims);
        assert!(!accepted.executable_policy);
        assert!(!accepted.candidate_identity_matches());
        assert!(!accepted.both_verifiers_pass());
        assert_ne!(accepted.audit, Some(Verdict::Pass));
        for count in 0..SUCCESS.len() {
            let state = advance(&model, &SUCCESS[..count]);
            assert!(model.step(&state, Action::Accepted).unwrap().accepted());
            let aborted = model
                .step(
                    &state,
                    Action::Abort {
                        verdict: Verdict::Unknown,
                    },
                )
                .unwrap();
            assert!(model.step(&aborted, Action::Accepted).unwrap().accepted());
        }
        assert!(model.step(&accepted, Action::Rejected).is_none());
        assert!(model.step(&accepted, Action::Accepted).is_none());
    }
}

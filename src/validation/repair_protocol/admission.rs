//! Typed production admission evidence and its finite refinement check.
//!
//! `Evidence` is the single decision core for source repair admission.
//! `trace` maps one evidence record to the protocol event sequence.
//! `check` enumerates every evidence record and validates the protocol model.
//!
//! The check covers the finite decision abstraction only. It does not prove
//! the verifier implementations, the checker closure, or host behavior.

use super::model::Verdict;
use super::{Event, FrozenBindings, Subject, Trace, validate_trace};
use serde::{Deserialize, Serialize};

pub(crate) const THEOREM: &str = "production_admission_refines_finite_repair_protocol_v1";

const CORE_SOURCE: &str = include_str!("admission.rs");

/// One verifier outcome and its subject comparison.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckedVerdict {
    pub verdict: Verdict,
    pub identity_matches: bool,
}

/// The complete evidence record for one candidate decision.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Evidence {
    pub frozen_claims: bool,
    pub executable_policy: bool,
    pub source_bound: bool,
    pub verus: CheckedVerdict,
    pub lean: CheckedVerdict,
    pub audit: Option<CheckedVerdict>,
    pub final_identity: bool,
}

/// The actual subjects for one production trace.
///
/// The refinement check omits these values and uses a faithful alternate
/// subject for each mismatch. Production keeps the observed subject so the
/// retained trace names the exact object that differed.
#[derive(Debug, Default)]
pub(crate) struct TraceSubjects {
    pub verus: Option<Subject>,
    pub lean: Option<Subject>,
    pub audit: Option<Subject>,
    pub final_identity: Option<Subject>,
}

impl Evidence {
    /// The production decision. Every gate and every identity must hold.
    pub(crate) fn accepted(&self) -> bool {
        self.frozen_claims
            && self.executable_policy
            && self.source_bound
            && self.verus.verdict == Verdict::Pass
            && self.verus.identity_matches
            && self.lean.verdict == Verdict::Pass
            && self.lean.identity_matches
            && self
                .audit
                .is_some_and(|audit| audit.verdict == Verdict::Pass && audit.identity_matches)
            && self.final_identity
    }

    /// A mismatch at any checked stage persists to the final decision.
    pub(crate) fn identities_match(&self) -> bool {
        self.verus.identity_matches
            && self.lean.identity_matches
            && self.audit.is_none_or(|audit| audit.identity_matches)
            && self.final_identity
    }

    /// The protocol events for this evidence record, without a decision.
    ///
    /// Production appends the decision from `accepted`, so the trace and the
    /// decision cannot use different evidence. A failed gate stops the trace
    /// at that gate, because only rejection can follow it.
    pub(crate) fn trace(
        &self,
        task: &str,
        bindings: FrozenBindings,
        subject: Subject,
        actual: Option<&TraceSubjects>,
    ) -> Trace {
        let alternate = alternate_subject();
        let chosen = |matches: bool, observed: Option<&Subject>| {
            observed.cloned().unwrap_or_else(|| {
                if matches {
                    subject.clone()
                } else {
                    alternate.clone()
                }
            })
        };
        let mut trace = Trace::new(task);
        trace.frozen = Some(bindings.clone());
        trace.subject = Some(subject.clone());
        trace.events.push(Event::FrozenClaims {
            matched: self.frozen_claims,
            bindings,
        });
        if !self.frozen_claims {
            return trace;
        }
        trace.events.push(Event::Executable {
            matched: self.executable_policy,
        });
        if !self.executable_policy {
            return trace;
        }
        trace.events.push(Event::SourceBound {
            subject: chosen(self.source_bound, None),
        });
        if !self.source_bound {
            return trace;
        }
        trace.events.push(Event::Verus {
            verdict: self.verus.verdict,
            subject: chosen(
                self.verus.identity_matches,
                actual.and_then(|value| value.verus.as_ref()),
            ),
        });
        trace.events.push(Event::Lean {
            verdict: self.lean.verdict,
            subject: chosen(
                self.lean.identity_matches,
                actual.and_then(|value| value.lean.as_ref()),
            ),
        });
        if self.lean.verdict == Verdict::Pass {
            let Some(audit) = self.audit else {
                // The protocol stops in the audit phase. The caller appends
                // Rejected, which every non-terminal phase allows.
                return trace;
            };
            trace.events.push(Event::Audit {
                verdict: audit.verdict,
                subject: chosen(
                    audit.identity_matches,
                    actual.and_then(|value| value.audit.as_ref()),
                ),
            });
        }
        trace.events.push(Event::FinalIdentity {
            matched: self.final_identity,
            subject: chosen(
                self.final_identity,
                actual.and_then(|value| value.final_identity.as_ref()),
            ),
        });
        trace
    }
}

/// The result of the finite refinement check.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Refinement {
    pub theorem: &'static str,
    pub core_blake3: String,
    pub evidence_records: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub passed: bool,
    pub detail: Option<String>,
}

/// Source identity for the decision core recorded with each claim.
pub(crate) fn core_blake3() -> String {
    blake3::hash(CORE_SOURCE.as_bytes()).to_hex().to_string()
}

/// Enumerate every evidence record, validate its protocol trace, and compare
/// the protocol decision with the production decision.
pub(crate) fn check() -> Refinement {
    let mut records = 0usize;
    let mut accepted = 0usize;
    let mut failure = None;
    let bindings = bindings();
    let subject = subject();
    for evidence in evidence_space() {
        records += 1;
        if evidence.accepted() {
            accepted += 1;
        }
        let mut trace = evidence.trace(
            "admission-refinement",
            bindings.clone(),
            subject.clone(),
            None,
        );
        trace.events.push(if evidence.accepted() {
            Event::Accepted {}
        } else {
            Event::Rejected {}
        });
        match validate_trace(&trace) {
            Ok(check) => {
                if !check.valid || !check.complete || check.accepted != evidence.accepted() {
                    failure = Some(format!(
                        "Evidence {evidence:?} produced valid={} complete={} accepted={}",
                        check.valid, check.complete, check.accepted
                    ));
                    break;
                }
            }
            Err(error) => {
                failure = Some(format!(
                    "Evidence {evidence:?} produced an invalid trace: {error:#}"
                ));
                break;
            }
        }
    }
    Refinement {
        theorem: THEOREM,
        core_blake3: core_blake3(),
        evidence_records: records,
        accepted,
        rejected: records.saturating_sub(accepted),
        passed: failure.is_none(),
        detail: failure,
    }
}

fn evidence_space() -> Vec<Evidence> {
    let mut all = Vec::with_capacity(50_176);
    for frozen_claims in [false, true] {
        for executable_policy in [false, true] {
            for source_bound in [false, true] {
                for verus in Verdict::ALL {
                    for verus_identity in [false, true] {
                        for lean in Verdict::ALL {
                            for lean_identity in [false, true] {
                                for audit in
                                    std::iter::once(None).chain(Verdict::ALL.into_iter().map(Some))
                                {
                                    for audit_identity in [false, true] {
                                        for final_identity in [false, true] {
                                            all.push(Evidence {
                                                frozen_claims,
                                                executable_policy,
                                                source_bound,
                                                verus: CheckedVerdict {
                                                    verdict: verus,
                                                    identity_matches: verus_identity,
                                                },
                                                lean: CheckedVerdict {
                                                    verdict: lean,
                                                    identity_matches: lean_identity,
                                                },
                                                audit: audit.map(|verdict| CheckedVerdict {
                                                    verdict,
                                                    identity_matches: audit_identity,
                                                }),
                                                final_identity,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    all
}

fn digest(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn bindings() -> FrozenBindings {
    FrozenBindings {
        original_source_blake3: digest("admission original"),
        contract_blake3: digest("admission contract"),
        harness_blake3: None,
    }
}

fn subject() -> Subject {
    Subject {
        candidate_blake3: digest("admission candidate"),
        checked_source_blake3: digest("admission checked source"),
        checker_blake3: digest("admission checker"),
    }
}

fn alternate_subject() -> Subject {
    Subject {
        candidate_blake3: digest("other candidate"),
        checked_source_blake3: digest("other checked source"),
        checker_blake3: digest("other checker"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted() -> Evidence {
        Evidence {
            frozen_claims: true,
            executable_policy: true,
            source_bound: true,
            verus: CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            },
            lean: CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            },
            audit: Some(CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            }),
            final_identity: true,
        }
    }

    #[test]
    fn every_gate_is_required() {
        let base = accepted();
        assert!(base.accepted());
        for evidence in [
            Evidence {
                frozen_claims: false,
                ..base
            },
            Evidence {
                executable_policy: false,
                ..base
            },
            Evidence {
                source_bound: false,
                ..base
            },
            Evidence {
                verus: CheckedVerdict {
                    identity_matches: false,
                    ..base.verus
                },
                ..base
            },
            Evidence {
                lean: CheckedVerdict {
                    identity_matches: false,
                    ..base.lean
                },
                ..base
            },
            Evidence {
                audit: None,
                ..base
            },
            Evidence {
                audit: Some(CheckedVerdict {
                    identity_matches: false,
                    ..base.audit.unwrap()
                }),
                ..base
            },
            Evidence {
                final_identity: false,
                ..base
            },
        ] {
            assert!(!evidence.accepted(), "{evidence:?}");
        }
    }

    #[test]
    fn non_pass_verdicts_reject() {
        let base = accepted();
        for verdict in Verdict::ALL {
            if verdict == Verdict::Pass {
                continue;
            }
            assert!(
                !Evidence {
                    verus: CheckedVerdict {
                        verdict,
                        identity_matches: true
                    },
                    ..base
                }
                .accepted()
            );
            assert!(
                !Evidence {
                    lean: CheckedVerdict {
                        verdict,
                        identity_matches: true
                    },
                    ..base
                }
                .accepted()
            );
            assert!(
                !Evidence {
                    audit: Some(CheckedVerdict {
                        verdict,
                        identity_matches: true
                    }),
                    ..base
                }
                .accepted()
            );
        }
    }

    #[test]
    fn the_finite_refinement_holds() {
        let check = check();
        assert!(check.passed, "{check:?}");
        assert_eq!(check.accepted, 1);
        assert_eq!(check.rejected + check.accepted, check.evidence_records);
        assert_eq!(check.evidence_records, 50_176);
    }

    #[test]
    fn a_production_trace_keeps_the_observed_mismatch() {
        let primary = subject();
        let other = alternate_subject();
        let evidence = Evidence {
            verus: CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: false,
            },
            ..accepted()
        };
        let subjects = TraceSubjects {
            verus: Some(other.clone()),
            lean: Some(primary.clone()),
            audit: Some(primary.clone()),
            final_identity: Some(primary.clone()),
        };
        let mut trace = evidence.trace(
            "production-mismatch",
            bindings(),
            primary.clone(),
            Some(&subjects),
        );
        trace.events.push(Event::Rejected {});
        let check = validate_trace(&trace).expect("the trace validates");
        assert!(check.valid);
        assert!(!check.accepted);
        assert!(
            matches!(&trace.events[3], Event::Verus { subject, .. } if subject == &other),
            "the trace keeps the observed subject"
        );
    }
}

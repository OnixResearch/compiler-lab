//! A bounded liveness skeleton for the repair acceptance protocol.
//!
//! The state keeps the decision phase. The transition relation is relaxed to
//! any non-complete successor, or stutter at completion. Every actual
//! `RepairAcceptance.Next` step is inside that relaxation.
#![allow(unused_imports)]
use verus_temporal_logic::action::*;
use verus_temporal_logic::defs::*;
use verus_temporal_logic::rules::*;
use vstd::prelude::*;

verus! {

enum Phase {
    Frozen,
    Executable,
    Source,
    Verus,
    Lean,
    Audit,
    Final,
    Decision,
    RejectionOnly,
    Accepted,
    Rejected,
}

struct RepairState {
    phase: Phase,
}

spec fn init() -> StatePred<RepairState> {
    |s: RepairState| s.phase == Phase::Frozen
}

spec fn complete() -> StatePred<RepairState> {
    |s: RepairState| s.phase == Phase::Accepted || s.phase == Phase::Rejected
}

spec fn not_complete() -> StatePred<RepairState> {
    |s: RepairState| !complete()(s)
}

spec fn reject() -> Action<RepairState, (), ()> {
    Action {
        precondition: |input: (), s: RepairState| not_complete()(s),
        transition: |input: (), s: RepairState| {
            (RepairState { phase: Phase::Rejected }, ())
        },
    }
}

spec fn next_relaxed() -> ActionPred<RepairState> {
    |s: RepairState, s_prime: RepairState| {
        !complete()(s) || s_prime.phase == s.phase
    }
}

proof fn repair_eventually_decides(model: TempPred<RepairState>)
    requires
        model.entails(lift_state(init())),
        model.entails(always(lift_action(next_relaxed()))),
        model.entails(reject().weak_fairness(())),
    ensures
        model.entails(eventually(lift_state(complete())))
{
    assert(lift_state(init()).entails(lift_state(not_complete()))) by {
        assert forall |s: RepairState| #[trigger] init()(s) implies not_complete()(s) by {}
    };

    assert(model.entails(lift_state(not_complete()).leads_to(lift_state(complete())))) by {
        reject().wf1((), model, next_relaxed(), not_complete(), complete());
    };

    assert(model.entails(lift_state(init()).leads_to(lift_state(not_complete())))) by {
        entails_implies_leads_to(model, lift_state(init()), lift_state(not_complete()));
    };

    leads_to_trans(
        model,
        lift_state(init()),
        lift_state(not_complete()),
        lift_state(complete()),
    );
    leads_to_apply(model, lift_state(init()), lift_state(complete()));
}

fn main() {}

}

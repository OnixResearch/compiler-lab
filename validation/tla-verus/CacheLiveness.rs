//! Cache decision liveness over the phase/request/restart projection.
//!
//! The abstract state keeps only the control fields that affect
//! `EventuallyReports`. The full cache state projects onto this state.
#![allow(unused_imports)]
use verus_temporal_logic::action::*;
use verus_temporal_logic::defs::*;
use verus_temporal_logic::rules::*;
use vstd::prelude::*;

verus! {

const REQUEST_COUNT: u64 = 2;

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

struct CacheState {
    phase: Phase,
    request: nat,
    restarted: bool,
}

spec fn active(s: CacheState) -> bool {
    s.phase != Phase::Start && s.phase != Phase::Reported && s.phase != Phase::Done
}

spec fn done(s: CacheState) -> bool {
    s.phase == Phase::Done
}

spec fn shape(s: CacheState) -> bool {
    s.request <= REQUEST_COUNT as nat
        && (s.phase == Phase::Done <==> s.request == REQUEST_COUNT as nat)
        && (s.phase != Phase::Done ==> s.request < REQUEST_COUNT as nat)
}

spec fn done_shape() -> StatePred<CacheState> {
    |s: CacheState| done(s) && shape(s)
}

spec fn phase_rank(p: Phase, restarted: bool) -> nat {
    match p {
        Phase::Start => if restarted { 19 } else { 20 },
        Phase::Lookup => if restarted { 16 } else { 17 },
        Phase::Build => if restarted { 14 } else { 15 },
        Phase::Bind => if restarted { 12 } else { 13 },
        Phase::Execute => if restarted { 10 } else { 11 },
        Phase::Publish => if restarted { 8 } else { 9 },
        Phase::Report => if restarted { 6 } else { 7 },
        Phase::Reported => if restarted { 4 } else { 5 },
        Phase::Done => 0,
    }
}

spec fn rank(s: CacheState) -> nat {
    ((REQUEST_COUNT as nat - s.request) * 32 + phase_rank(s.phase, s.restarted)) as nat
}

spec fn next_actual() -> ActionPred<CacheState> {
    |s: CacheState, s_prime: CacheState| {
        ||| s.phase == Phase::Start
            && s_prime.phase == Phase::Lookup
            && s_prime.request == s.request
            && !s_prime.restarted
        ||| s.phase == Phase::Lookup
            && (s_prime.phase == Phase::Build || s_prime.phase == Phase::Bind)
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| s.phase == Phase::Build
            && (s_prime.phase == Phase::Bind || s_prime.phase == Phase::Report)
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| s.phase == Phase::Bind
            && (s_prime.phase == Phase::Report || s_prime.phase == Phase::Execute || s_prime.phase == Phase::Publish)
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| s.phase == Phase::Execute
            && (s_prime.phase == Phase::Publish || s_prime.phase == Phase::Report)
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| s.phase == Phase::Publish
            && s_prime.phase == Phase::Report
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| active(s)
            && s_prime.phase == Phase::Reported
            && s_prime.request == s.request
            && s_prime.restarted == s.restarted
        ||| s.phase == Phase::Reported
            && s.request < REQUEST_COUNT as nat
            && s_prime.request == s.request + 1
            && (s_prime.phase == Phase::Start || s_prime.phase == Phase::Done)
            && (s_prime.phase == Phase::Done <==> s_prime.request == REQUEST_COUNT as nat)
            && s_prime.restarted == s.restarted
        ||| active(s)
            && !s.restarted
            && s_prime.phase == s.phase
            && s_prime.request == s.request
            && s_prime.restarted
    }
}

spec fn next_vars() -> ActionPred<CacheState> {
    |s: CacheState, s_prime: CacheState| {
        next_actual()(s, s_prime) || s_prime == s
    }
}

spec fn p(n: nat) -> StatePred<CacheState> {
    |s: CacheState| shape(s) && rank(s) > 0 && rank(s) <= n
}

spec fn q(n: nat) -> StatePred<CacheState> {
    |s: CacheState| shape(s) && rank(s) < n
}

proof fn next_step(s: CacheState, s_prime: CacheState)
    requires
        shape(s),
        next_actual()(s, s_prime),
    ensures
        shape(s_prime),
        rank(s_prime) < rank(s),
{
    if s.phase == Phase::Start {
        assert(s_prime.phase == Phase::Lookup);
        assert(s_prime.request == s.request);
        assert(!s_prime.restarted);
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Lookup {
        if s_prime.phase == Phase::Build || s_prime.phase == Phase::Bind {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Build {
        if s_prime.phase == Phase::Bind || s_prime.phase == Phase::Report {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Bind {
        if s_prime.phase == Phase::Report || s_prime.phase == Phase::Execute || s_prime.phase == Phase::Publish {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Execute {
        if s_prime.phase == Phase::Publish || s_prime.phase == Phase::Report {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Publish {
        if s_prime.phase == Phase::Report {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Report {
        if s_prime.phase == Phase::Reported {
            assert(s_prime.request == s.request);
            assert(s_prime.restarted == s.restarted);
        } else {
            assert(s_prime.phase == s.phase);
            assert(s_prime.restarted);
        }
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else if s.phase == Phase::Reported {
        assert(s_prime.request == s.request + 1);
        assert(s_prime.phase == Phase::Start || s_prime.phase == Phase::Done);
        assert(s_prime.restarted == s.restarted);
        assert(shape(s_prime));
        assert(rank(s_prime) < rank(s));
    } else {
        assert(s.phase == Phase::Done);
        assert(false);
    }
}

proof fn enabled_at_p(n: nat, s: CacheState)
    requires p(n)(s)
    ensures enabled(next_actual())(s)
{
    match s.phase {
        Phase::Start => {
            let s_prime = CacheState { phase: Phase::Lookup, request: s.request, restarted: false };
            assert(next_actual()(s, s_prime));
        }
        Phase::Lookup => {
            let s_prime = CacheState { phase: Phase::Build, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Build => {
            let s_prime = CacheState { phase: Phase::Bind, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Bind => {
            let s_prime = CacheState { phase: Phase::Execute, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Execute => {
            let s_prime = CacheState { phase: Phase::Publish, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Publish => {
            let s_prime = CacheState { phase: Phase::Report, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Report => {
            let s_prime = CacheState { phase: Phase::Reported, request: s.request, restarted: s.restarted };
            assert(next_actual()(s, s_prime));
        }
        Phase::Reported => {
            assert(s.request < REQUEST_COUNT);
            let s_prime = CacheState {
                phase: if s.request + 1 == REQUEST_COUNT as nat { Phase::Done } else { Phase::Start },
                request: s.request + 1,
                restarted: s.restarted,
            };
            assert(next_actual()(s, s_prime));
        }
        Phase::Done => {
            assert(rank(s) == 0);
        }
    }
}

proof fn reports_by_rank(model: TempPred<CacheState>, n: nat)
    requires
        model.entails(always(lift_action(next_vars()))),
        model.entails(weak_fairness(next_actual())),
    ensures
        model.entails(lift_state(p(n)).leads_to(lift_state(done_shape()))),
    decreases n,
{
    if n == 0 {
        leads_to_self(lift_state(p(0)));
    } else if n == 1 {
        assert forall |s, s_prime: CacheState| p(1)(s) && #[trigger] next_vars()(s, s_prime)
            implies p(1)(s_prime) || q(1)(s_prime) by {
            if next_actual()(s, s_prime) {
                next_step(s, s_prime);
            }
        };
        assert forall |s, s_prime: CacheState| p(1)(s) && #[trigger] next_vars()(s, s_prime) && next_actual()(s, s_prime)
            implies q(1)(s_prime) by {
            next_step(s, s_prime);
        };
        assert forall |s: CacheState| #[trigger] p(1)(s) implies enabled(next_actual())(s) by {
            enabled_at_p(1, s);
        };
        wf1(model, next_vars(), next_actual(), p(1), q(1));
        assert forall |s: CacheState| #[trigger] q(1)(s) <==> done_shape()(s) by {}
        temp_pred_equality(lift_state(q(1)), lift_state(done_shape()));
    } else {
        assert forall |s, s_prime: CacheState| p(n)(s) && #[trigger] next_vars()(s, s_prime)
            implies p(n)(s_prime) || q(n)(s_prime) by {
            if next_actual()(s, s_prime) {
                next_step(s, s_prime);
            }
        };
        assert forall |s, s_prime: CacheState| p(n)(s) && #[trigger] next_vars()(s, s_prime) && next_actual()(s, s_prime)
            implies q(n)(s_prime) by {
            next_step(s, s_prime);
        };
        assert forall |s: CacheState| #[trigger] p(n)(s) implies enabled(next_actual())(s) by {
            enabled_at_p(n, s);
        };
        wf1(model, next_vars(), next_actual(), p(n), q(n));
        reports_by_rank(model, (n - 1) as nat);
        assert forall |s: CacheState| #[trigger] q(n)(s) <==> (done_shape()(s) || p((n - 1) as nat)(s)) by {}
        temp_pred_equality(lift_state(q(n)), lift_state(done_shape()).or(lift_state(p((n - 1) as nat))));
        leads_to_self(lift_state(done_shape()));
        or_leads_to(
            model,
            lift_state(done_shape()),
            lift_state(p((n - 1) as nat)),
            lift_state(done_shape()),
        );
        leads_to_trans(
            model,
            lift_state(p(n)),
            lift_state(q(n)),
            lift_state(done_shape()),
        );
    }
}

spec fn init() -> StatePred<CacheState> {
    |s: CacheState| {
        s.phase == Phase::Start && s.request == 0 && !s.restarted
    }
}

proof fn cache_eventually_reports(model: TempPred<CacheState>)
    requires
        model.entails(lift_state(init())),
        model.entails(always(lift_action(next_vars()))),
        model.entails(weak_fairness(next_actual())),
    ensures
        model.entails(eventually(lift_state(|s: CacheState| done(s))))
{
    reports_by_rank(model, 100);
    assert(lift_state(init()).entails(lift_state(p(100)))) by {
        assert forall |s: CacheState| #[trigger] init()(s) implies p(100)(s) by {
            assert(shape(s));
            assert(rank(s) == 84);
        }
    };
    entails_implies_leads_to(model, lift_state(init()), lift_state(p(100)));
    entails_implies_leads_to(model, lift_state(done_shape()), lift_state(|s: CacheState| done(s)));
    leads_to_trans(
        model,
        lift_state(init()),
        lift_state(p(100)),
        lift_state(done_shape()),
    );
    leads_to_trans(
        model,
        lift_state(init()),
        lift_state(done_shape()),
        lift_state(|s: CacheState| done(s)),
    );
    leads_to_apply(model, lift_state(init()), lift_state(|s: CacheState| done(s)));
}

fn main() {}

}

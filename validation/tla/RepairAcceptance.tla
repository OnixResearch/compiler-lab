---- MODULE RepairAcceptance ----
EXTENDS Naturals

CONSTANT AllowUnsafe

Verdicts == {"pass","fail","unknown","unsupported","timeout","storage_limit","checker_error"}
VARIABLES phase, frozenClaims, executablePolicy, sourceBound, identitiesMatch,
          verus, lean, audit, finalIdentityMatched
vars == <<phase, frozenClaims, executablePolicy, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
Phases == {"frozen_claims","executable","source_bound","verus_stage","lean_stage","audit_stage",
           "final_identity","decision","rejection_only","accepted","rejected"}
Outs == Verdicts \cup {"unset"}
BOOL == {TRUE, FALSE}

TypeOK == /\ phase \in Phases /\ frozenClaims \in BOOL /\ executablePolicy \in BOOL
          /\ sourceBound \in BOOL /\ identitiesMatch \in BOOL /\ verus \in Outs /\ lean \in Outs
          /\ audit \in Outs /\ finalIdentityMatched \in BOOL

Init == /\ phase = "frozen_claims" /\ frozenClaims = FALSE /\ executablePolicy = FALSE
        /\ sourceBound = FALSE /\ identitiesMatch = TRUE /\ verus = "unset" /\ lean = "unset"
        /\ audit = "unset" /\ finalIdentityMatched = FALSE

IsComplete == phase \in {"accepted","rejected"}
CandidateIdentityMatches == sourceBound /\ identitiesMatch /\ verus # "unset" /\ lean # "unset"
                            /\ audit # "unset" /\ finalIdentityMatched
BothVerifiersPass == verus = "pass" /\ lean = "pass"
AcceptanceReady == frozenClaims /\ executablePolicy /\ CandidateIdentityMatches /\ BothVerifiersPass /\ audit = "pass"

Reject == /\ ~IsComplete /\ phase' = "rejected"
          /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
Accept == /\ ~IsComplete /\ (AllowUnsafe \/ (phase = "decision" /\ AcceptanceReady))
          /\ phase' = "accepted"
          /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
Abort(v) == /\ ~IsComplete /\ v # "pass" /\ phase # "rejection_only" /\ phase' = "rejection_only"
            /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>

RecordFrozen(m) == /\ phase = "frozen_claims" /\ frozenClaims' = m
   /\ phase' = (IF m THEN "executable" ELSE "rejection_only")
   /\ UNCHANGED <<executablePolicy, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
RecordExec(m) == /\ phase = "executable" /\ executablePolicy' = m
   /\ phase' = (IF m THEN "source_bound" ELSE "rejection_only")
   /\ UNCHANGED <<frozenClaims, sourceBound, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
RecordSource(m) == /\ phase = "source_bound" /\ sourceBound' = m
   /\ phase' = (IF m THEN "verus_stage" ELSE "rejection_only")
   /\ UNCHANGED <<frozenClaims, executablePolicy, identitiesMatch, verus, lean, audit, finalIdentityMatched>>
RecordVerus(v, i) == /\ phase = "verus_stage" /\ verus' = v /\ identitiesMatch' = (identitiesMatch /\ i)
   /\ phase' = "lean_stage"
   /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, lean, audit, finalIdentityMatched>>
RecordLean(v, i) == /\ phase = "lean_stage" /\ lean' = v /\ identitiesMatch' = (identitiesMatch /\ i)
   /\ phase' = (IF v = "pass" THEN "audit_stage" ELSE "final_identity")
   /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, verus, audit, finalIdentityMatched>>
RecordAudit(v, i) == /\ phase = "audit_stage" /\ audit' = v /\ identitiesMatch' = (identitiesMatch /\ i)
   /\ phase' = "final_identity"
   /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, verus, lean, finalIdentityMatched>>
RecordFinal(m) == /\ phase = "final_identity" /\ finalIdentityMatched' = m
   /\ identitiesMatch' = (identitiesMatch /\ m) /\ phase' = "decision"
   /\ UNCHANGED <<frozenClaims, executablePolicy, sourceBound, verus, lean, audit>>

Next == \/ Reject \/ Accept
        \/ \E v \in Verdicts : Abort(v)
        \/ \E m \in BOOL : RecordFrozen(m) \/ RecordExec(m) \/ RecordSource(m) \/ RecordFinal(m)
        \/ \E v \in Verdicts, i \in BOOL : RecordVerus(v, i) \/ RecordLean(v, i) \/ RecordAudit(v, i)

Spec == Init /\ [][Next]_vars /\ WF_vars(Reject)

AcceptedRequiresFrozenClaims == phase = "accepted" => frozenClaims
AcceptedRequiresExecutablePolicy == phase = "accepted" => executablePolicy
AcceptedRequiresCandidateIdentity == phase = "accepted" => CandidateIdentityMatches
AcceptedRequiresBothVerifiers == phase = "accepted" => BothVerifiersPass
AcceptedRequiresAssumptionAudit == phase = "accepted" => audit = "pass"
EventuallyDecides == <>IsComplete
====

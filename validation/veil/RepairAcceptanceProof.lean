module

public import Veil

/-!
# Repair acceptance protocol in Veil

This module hand-translates the Stateright repair acceptance model.
Every stage advances, and the maximum rank is ten.
The module keeps the same actions, guards, and bounds as `repair_protocol::model`.
-/

veil module RepairAcceptanceProof

/-  A recorded verdict, or `unset` before the stage runs.  -/
enum outcome = {unset, pass, fail, unknown, unsupported, timeout, storage_limit, checker_error}

/-  The protocol phase, which is the bounded rank of one state.  -/
enum phase_kind =
  { frozen_claims, executable, source_bound, verus_stage, lean_stage, audit_stage,
    final_identity, decision, rejection_only, accepted, rejected }

individual currentPhase : phase_kind
individual frozenClaims : Bool
individual executablePolicy : Bool
individual sourceBound : Bool
individual identitiesMatch : Bool
individual verus : outcome
individual lean : outcome
individual audit : outcome
individual finalIdentityMatched : Bool

/-  The Stateright `allow_unsafe_acceptance` configuration flag.  -/
immutable individual allowUnsafeAcceptance : Bool

#gen_state

ghost relation candidateIdentityMatches :=
  sourceBound ∧ identitiesMatch ∧ verus ≠ unset ∧ lean ≠ unset ∧ audit ≠ unset
    ∧ finalIdentityMatched

ghost relation bothVerifiersPass := verus = pass ∧ lean = pass

ghost relation acceptanceReady :=
  frozenClaims ∧ executablePolicy ∧ candidateIdentityMatches ∧ bothVerifiersPass
    ∧ audit = pass

ghost relation isAccepted := currentPhase = accepted

ghost relation isComplete := currentPhase = accepted ∨ currentPhase = rejected

after_init {
  currentPhase := frozen_claims
  frozenClaims := false
  executablePolicy := false
  sourceBound := false
  identitiesMatch := true
  verus := unset
  lean := unset
  audit := unset
  finalIdentityMatched := false
}

/-  Any state can reject.  -/
action reject {
  require ¬ isComplete
  currentPhase := rejected
}

/-  Acceptance needs a ready decision, unless the configuration allows otherwise.  -/
action accept {
  require ¬ isComplete
  require allowUnsafeAcceptance ∨ (currentPhase = decision ∧ acceptanceReady)
  currentPhase := accepted
}

/-  Any non-pass verdict aborts outside the rejection-only phase.  -/
action abort (v : outcome) {
  require ¬ isComplete
  require v ≠ pass ∧ v ≠ unset
  require currentPhase ≠ rejection_only
  currentPhase := rejection_only
}

action recordFrozenClaims (matched : Bool) {
  require currentPhase = frozen_claims
  frozenClaims := matched
  if matched then
    currentPhase := executable
  else
    currentPhase := rejection_only
}

action recordExecutablePolicy (matched : Bool) {
  require currentPhase = executable
  executablePolicy := matched
  if matched then
    currentPhase := source_bound
  else
    currentPhase := rejection_only
}

action recordSourceBound (matched : Bool) {
  require currentPhase = source_bound
  sourceBound := matched
  if matched then
    currentPhase := verus_stage
  else
    currentPhase := rejection_only
}

action recordVerus (v : outcome) (identityMatches : Bool) {
  require currentPhase = verus_stage
  require v ≠ unset
  verus := v
  identitiesMatch := identitiesMatch ∧ identityMatches
  currentPhase := lean_stage
}

action recordLean (v : outcome) (identityMatches : Bool) {
  require currentPhase = lean_stage
  require v ≠ unset
  lean := v
  identitiesMatch := identitiesMatch ∧ identityMatches
  if v = pass then
    currentPhase := audit_stage
  else
    currentPhase := final_identity
}

action recordAudit (v : outcome) (identityMatches : Bool) {
  require currentPhase = audit_stage
  require v ≠ unset
  audit := v
  identitiesMatch := identitiesMatch ∧ identityMatches
  currentPhase := final_identity
}

action recordFinalIdentity (matched : Bool) {
  require currentPhase = final_identity
  finalIdentityMatched := matched
  identitiesMatch := identitiesMatch ∧ matched
  currentPhase := decision
}

safety [AcceptedRequiresFrozenClaims] isAccepted → frozenClaims
safety [AcceptedRequiresExecutablePolicy] isAccepted → executablePolicy
safety [AcceptedRequiresCandidateIdentity] isAccepted → candidateIdentityMatches
safety [AcceptedRequiresBothVerifiers] isAccepted → bothVerifiersPass
safety [AcceptedRequiresAssumptionAudit] isAccepted → audit = pass

/-  Every non-complete state has an enabled action, so weak fairness decides.  -/
temporal [EventuallyDecides] 𝒲ℱ reject → ◇ ⌜ isComplete ⌝

/- Acceptance needs the safe configuration for these proofs. -/
assumption [safe_acceptance_configuration] ¬ allowUnsafeAcceptance

#gen_spec

#check_invariants
#updr

end RepairAcceptanceProof

module

public import Veil

/-!
# Cache publication and reuse decision model in Veil

This module hand-translates the Stateright cache decision model.
Each Veil action matches one Stateright `Action` variant.
The request count, the execution bound, and the stale-reuse control are theory
values.
-/

veil module CacheDecisionRun

/- A recorded verdict, or `unset` before a build runs. -/
enum cache_verdict = {unset, pass, fail, timeout, storage_limit, unavailable, checker_error}

/- The source of the candidate result. -/
enum origin_kind = {no_origin, build_origin, cache_origin}

/- The decision phase, which advances through one request. -/
enum cache_phase =
  { start_phase, lookup_phase, build_phase, bind_phase, execute_phase,
    publish_phase, report_phase, reported_phase, done_phase }

individual currentPhase : cache_phase
individual request : Nat
individual cachePublished : Bool
individual cacheAvailable : Bool
individual cacheMatches : Bool
individual origin : origin_kind
individual buildVerdict : cache_verdict
individual compilerVerified : Bool
individual inputsMatch : Bool
individual artifactMatch : Bool
individual epochCurrent : Bool
individual executionMatch : Bool
individual restarted : Bool
individual published : Bool
individual reportedSuccess : Bool

immutable individual requestCount : Nat
immutable individual needsExecution : Bool
immutable individual allowStaleReuse : Bool

#gen_state

/- A stale reuse needs an available cache entry. -/
ghost relation eligible :=
  ((origin = build_origin ∧ buildVerdict = pass ∧ compilerVerified)
      ∨ (origin = cache_origin ∧ cacheAvailable ∧ cacheMatches)
      ∨ (allowStaleReuse ∧ origin = cache_origin ∧ cacheAvailable))
    ∧ (inputsMatch ∨ (allowStaleReuse ∧ origin = cache_origin ∧ cacheAvailable))
    ∧ artifactMatch
    ∧ epochCurrent
    ∧ (¬ needsExecution ∨ executionMatch)

ghost relation active :=
  ¬ (currentPhase = start_phase ∨ currentPhase = reported_phase
    ∨ currentPhase = done_phase)

ghost relation complete := currentPhase = done_phase

after_init {
  currentPhase := start_phase
  request := 0
  cachePublished := false
  cacheAvailable := false
  cacheMatches := false
  origin := no_origin
  buildVerdict := unset
  compilerVerified := false
  inputsMatch := false
  artifactMatch := false
  epochCurrent := true
  executionMatch := false
  restarted := false
  published := false
  reportedSuccess := false
}

/- A request begins with what the cache holds. -/
action begin (cacheAvailableInput : Bool) (cacheMatchesInput : Bool) {
  require currentPhase = start_phase
  require ¬ cacheAvailableInput ∨ cachePublished
  require ¬ cacheMatchesInput ∨ cacheAvailableInput
  currentPhase := lookup_phase
  cachePublished := cacheAvailableInput
  cacheAvailable := cacheAvailableInput
  cacheMatches := cacheMatchesInput
  origin := no_origin
  buildVerdict := unset
  compilerVerified := false
  inputsMatch := false
  artifactMatch := false
  epochCurrent := true
  executionMatch := false
  restarted := false
  published := false
  reportedSuccess := false
}

/- A reuse needs a matching entry unless the stale control is on. -/
action lookup (reuse : Bool) {
  require currentPhase = lookup_phase
  require ¬ reuse ∨ (cacheAvailable ∧ (cacheMatches ∨ allowStaleReuse))
  if reuse then
    origin := cache_origin
    currentPhase := bind_phase
  else
    origin := build_origin
    currentPhase := build_phase
}

/- Only a verified pass reaches the binding stage. -/
action build (v : cache_verdict) (verified : Bool) {
  require currentPhase = build_phase
  require v ≠ unset
  buildVerdict := v
  compilerVerified := verified
  if v = pass ∧ verified then
    currentPhase := bind_phase
  else
    currentPhase := report_phase
}

/- A cache reuse also needs a matching cache entry for its inputs. -/
action bind (inputsMatchInput : Bool) (artifactMatchInput : Bool) (epochMatchInput : Bool) {
  require currentPhase = bind_phase
  if origin = cache_origin ∧ ¬ cacheMatches then
    inputsMatch := false
  else
    inputsMatch := inputsMatchInput
  artifactMatch := artifactMatchInput
  epochCurrent := epochCurrent ∧ epochMatchInput
  let inputsOk := inputsMatch
    ∨ (allowStaleReuse ∧ origin = cache_origin ∧ cacheAvailable)
  if ¬ inputsOk ∨ ¬ artifactMatchInput ∨ ¬ epochCurrent then
    currentPhase := report_phase
  else
    if needsExecution then
      currentPhase := execute_phase
    else
      currentPhase := publish_phase
}

action execute (matchResult : Bool) {
  require currentPhase = execute_phase
  executionMatch := matchResult
  if matchResult then
    currentPhase := publish_phase
  else
    currentPhase := report_phase
}

/- Publication needs an eligible candidate. -/
action publish {
  require currentPhase = publish_phase
  require eligible
  published := true
  cachePublished := true
  currentPhase := report_phase
}

/- A success report needs a published and eligible candidate. -/
action report (success : Bool) {
  require active
  require ¬ success
    ∨ (currentPhase = report_phase ∧ published ∧ eligible)
  reportedSuccess := success
  currentPhase := reported_phase
}

action nextRequest {
  require currentPhase = reported_phase
  request := request + 1
  if request = requestCount then
    currentPhase := done_phase
  else
    currentPhase := start_phase
}

/- One interruption makes the epoch stale for the rest of the request. -/
action restart {
  require active
  require ¬ restarted
  restarted := true
  epochCurrent := false
}

safety [SuccessfulResultMatchesInputs]
  reportedSuccess → inputsMatch

safety [SuccessRequiresBuildOrValidReuse]
  reportedSuccess →
    (origin = build_origin ∧ buildVerdict = pass ∧ compilerVerified)
      ∨ (origin = cache_origin ∧ cacheAvailable ∧ cacheMatches)

safety [SuccessRequiresArtifactIdentity]
  reportedSuccess → artifactMatch

safety [SuccessRequiresCurrentEpoch]
  reportedSuccess → epochCurrent

safety [SuccessRequiresRuntimeComparison]
  reportedSuccess → (¬ needsExecution ∨ executionMatch)

safety [FailedBuildCannotPublish]
  published → (origin = cache_origin ∨ (buildVerdict = pass ∧ compilerVerified))

/- Each request finishes while actions stay enabled. -/
temporal [EventuallyReports] 𝒲ℱ nextRequest → ◇ ⌜ complete ⌝

#gen_spec

/- The default bounds are two requests, an execution bound, and no stale reuse. -/
#model_check interpreted { } { requestCount := 2, needsExecution := true, allowStaleReuse := false }
#model_check interpreted { } { requestCount := 2, needsExecution := false, allowStaleReuse := false }
#temporal_check [EventuallyReports] { } { requestCount := 2, needsExecution := true, allowStaleReuse := false }

end CacheDecisionRun

# Vary operation sets by campaign

## ADDED Requirements

### Requirement: Freeze one explicit subset
r[swarm.mask]

An opt-in campaign MUST serialize one nonempty versioned mask before generation and use it for every trial.

#### Scenario: Reproduce the draw

- GIVEN a recorded version, campaign mask seed, case seed, size, and generator.
- WHEN the generator repeats the campaign.
- THEN the canonical mask and serialized cases match across both runs.

#### Scenario: Invalid subset

- GIVEN a mask with no operations or an unknown name.
- WHEN configuration starts.
- THEN the runner refuses the mask before the first trial.

### Requirement: Enforce the mask throughout a case
r[swarm.closure]

Generation, mutation, and reduction MUST exclude every out-of-mask case operation, including operations on paths that no test input takes.

#### Scenario: Singleton campaign

- GIVEN a mask containing only xor.
- WHEN generation and mutation encounter a shape that needs distinct operations.
- THEN both finish within the case bounds and every operation is xor.

#### Scenario: Hidden switch default

- GIVEN a legal case with a default arm changed to excluded mul.
- WHEN a reducer proposes that case without changing the observed failure.
- THEN the closure check rejects it before evaluation.

### Requirement: Retain provenance through reduction
r[swarm.identity]

Campaign, trial, replay, and reduced-case identity MUST include the original mask and policy version even if the case uses fewer operations.

#### Scenario: Equal case bytes

- GIVEN two different masks admit the same case.
- WHEN the campaign writes trial identities.
- THEN the identities differ. Replay refuses a bundle with the other mask.

#### Scenario: Closed reduction

- GIVEN a failure from an add and xor mask.
- WHEN reduction drops the only add but keeps the failure.
- THEN the reduced case still records the add and xor mask and reproduces the same failure.

### Requirement: Compare policies at matched cost
r[swarm.cost]

A comparison MUST use matched resource budgets, paired seeds, and the same compiler-region metric. It MUST retain all outcomes without a discovery claim.

#### Scenario: Matched pair

- GIVEN full-mask and subset arms with the declared budget and controls.
- WHEN the experiment finishes.
- THEN the report gives costs, region counts, failure signatures, and paired differences for both arms.

#### Scenario: Unmatched pair

- GIVEN a subset arm with twice the declared time budget.
- WHEN the experiment summarizes results.
- THEN the pair is ineligible for the matched comparison. Its raw costs remain visible.

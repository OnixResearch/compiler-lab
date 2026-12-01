# Test new semantic witnesses on the selected backends

## ADDED Requirements

### Requirement: Include saved inputs in semantic coverage
r[witness_execution.saved_baseline]

The profile MUST count baseline and search evaluations separately. It MUST exclude targets reached by either set from the unresolved set.

#### Scenario: Saved witness

- GIVEN the frozen seed 1 case contains the saved pair that takes the branch at step 5.
- WHEN the runner traces the saved rows.
- THEN the taken arm is baseline coverage and is not unresolved.

#### Scenario: Duplicate candidate

- GIVEN a search candidate equals a traced saved row.
- WHEN the runner selects witnesses for new targets.
- THEN it reuses the baseline trace and does not count a new search evaluation or gain.

### Requirement: Retain backend evidence for new witnesses
r[witness_execution.backend_evidence]

The profile MUST test selected new witnesses in a bounded child batch and retain each backend outcome. It MUST NOT change the parent inputs.

#### Scenario: Wrong arm

- GIVEN a labeled wrong-arm candidate agrees on the parent rows but differs on a new witness.
- WHEN the runner tests the witness on that candidate.
- THEN it retains the exact expected and observed words and a child bundle that reproduces the mismatch without search.

#### Scenario: Changed buffer word

- GIVEN the backend returns the expected scalar but a different output buffer word.
- WHEN the runner compares the child results.
- THEN it reports the witness row and the differing word.

#### Scenario: Untested witness

- GIVEN the model finds a witness but the execution budget is exhausted.
- WHEN the runner closes the report.
- THEN the target keeps its model evidence and the witness has no backend agreement verdict.

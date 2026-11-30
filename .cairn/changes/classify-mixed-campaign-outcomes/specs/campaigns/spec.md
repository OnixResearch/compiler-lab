# Count failures across all selected backends

## ADDED Requirements

### Requirement: Count each case by all observations
r[campaigns.case_classification]

The campaign MUST count a case with a failure as failed even when another selected backend is unavailable or unverified.

#### Scenario: Mixed result

- GIVEN one driver is unavailable and another reports compiler_failure.
- WHEN the campaign classifies the case in either observation order.
- THEN it counts one failed case and zero unverified cases.
- AND the console and JSON retain the failed classification.

#### Scenario: Unresolved result

- GIVEN one backend passes and every other backend is unavailable.
- WHEN the campaign classifies the case.
- THEN it counts one unverified case and zero failed cases.

#### Scenario: Complete agreement

- GIVEN all selected checks satisfy the full-pass predicate.
- WHEN the campaign classifies the case.
- THEN it counts one pass.

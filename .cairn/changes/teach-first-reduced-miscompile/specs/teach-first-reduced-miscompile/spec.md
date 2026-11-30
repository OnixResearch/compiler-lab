# Teach a first reproducible compiler disagreement

## ADDED Requirements

### Requirement: Show the same wrong result after reduction
r[first_guide.replay]

The guide MUST show the passing reference, failing candidate, reduced program, and replay verdict for one supported control.

#### Scenario: Wrong result control

- GIVEN the pinned affected compiler or named planted fault is available.
- WHEN a reader follows the comparison, reduction, and replay commands.
- THEN the same comparison fails on the reduced input and the guide identifies its origin.

#### Scenario: Missing compiler

- GIVEN the affected compiler is absent.
- WHEN the reader runs the prerequisite check.
- THEN the guide identifies the missing tool without calling it a miscompile.

### Requirement: Separate tutorials from detailed contracts
r[first_guide.reference]

The documentation index MUST direct new users to the short exercise and specialists to current lane contracts without losing existing reference links.

#### Scenario: Existing reference link

- GIVEN a lane contract moves from the large validation guide.
- WHEN a reader follows its original index entry.
- THEN the entry reaches the current prerequisites, outcome meanings, and evidence contract.

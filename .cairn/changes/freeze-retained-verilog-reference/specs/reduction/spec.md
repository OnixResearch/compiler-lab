# Keep the reference program fixed during retained Verilog reduction

## ADDED Requirements

### Requirement: Keep the retained program pair unchanged
r[reduction.retained_reference]

Retained Verilog reduction MUST preserve the original reference instructions and module bytes while it minimizes the input witness.

#### Scenario: A smaller true witness

- GIVEN the module differs from the original model on one input row.
- WHEN the reducer removes an unrelated row.
- THEN the final check reproduces the original relation on the retained input.

#### Scenario: Reference change creates a mismatch

- GIVEN the original model agrees with the module on an input but deleting a step would create a mismatch.
- WHEN the reducer searches for a smaller witness.
- THEN it cannot accept that reference change or certify that input alone.

#### Scenario: Generated program reduction

- GIVEN the reducer has no external retained module.
- WHEN it simplifies a generated case.
- THEN it can still regenerate both sides and check the original failure predicate.

# Check branch variants on a frozen input set

## ADDED Requirements

### Requirement: Select an edit outside the frozen traces
r[input_variants.frozen_edit]

The runner MUST bind the ordered input set before mutation and check every row. Only an untaken arm may change. The observation contract and step sequence MUST stay fixed.

#### Scenario: Untaken arm

- GIVEN the immutable input set takes only one arm of a branch.
- WHEN the runner selects the other arm for mutation.
- THEN the pair retains the same inputs, buffers, condition, observation, and step count.

#### Scenario: No eligible arm

- GIVEN the frozen rows take both arms of every branch.
- WHEN the runner selects an edit.
- THEN it reports no eligible variant without removing inputs.

### Requirement: Separate invalid pairs from compiled disagreements
r[input_variants.checked_pair]

The checker MUST compare full model outputs before it runs the backends. A backend result MUST identify the exact programs, frozen rows, settings, and observed words.

#### Scenario: Input-limited agreement

- GIVEN the model outputs agree on the frozen rows and differ on a separate diagnostic input.
- WHEN the compiled results match the model on the frozen rows.
- THEN the report states agreement only for those rows.

#### Scenario: Taken-arm control

- GIVEN a control changes a taken arm and one frozen model output differs.
- WHEN the checker tests the pair.
- THEN it rejects the pair before compilation without reporting a compiler defect.

#### Scenario: Compiled discrepancy

- GIVEN the admitted model pair agrees on every word and the reference checks pass.
- WHEN a selected backend changes a return or buffer word.
- THEN the report retains both programs and the exact row and word for replay.

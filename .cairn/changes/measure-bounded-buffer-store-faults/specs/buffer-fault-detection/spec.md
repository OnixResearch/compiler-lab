# Measure omitted stores in bounded-buffer cases

## ADDED Requirements

### Requirement: Test one omitted write against all observed words
r[buffer_faults.full_observation]

The metric MUST omit only the write. It MUST preserve the step and compare the complete reference and mutant observations on the same rows.

#### Scenario: Visible final store

- GIVEN the last store changes a word from its initial value.
- WHEN the mutant suppresses that write.
- THEN the metric reports the differing output word even when the return word matches.

#### Scenario: No stores

- GIVEN a valid case has an empty output and no store.
- WHEN the metric measures the case.
- THEN the report records zero eligible stores and no detection rate for that case.

### Requirement: Separate overwritten stores from other undetected faults
r[buffer_faults.outcomes]

The report MUST count each site once. Only a later unconditional write to the same index may support the overwritten label.

#### Scenario: Repeated writes

- GIVEN the seed 2 fixture writes output word 0 three times.
- WHEN the runner suppresses each write in a separate run.
- THEN the two earlier sites are overwritten and the final site is detected.

#### Scenario: Undetected final write

- GIVEN a final write leaves its output word at the initial value on all frozen rows.
- WHEN the runner checks that site.
- THEN it reports undetected on those rows without an overwrite or all-input equivalence claim.

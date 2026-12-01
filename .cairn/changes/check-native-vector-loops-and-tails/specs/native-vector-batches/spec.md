# Check native vector loops and their tails

## ADDED Requirements

### Requirement: Check full batches and tails
r[vector_batches.prefix_words]

Both builds MUST use the same case and runtime lengths. Each output prefix MUST match the model. The output suffix and guards MUST stay unchanged.

#### Scenario: Empty batch

- GIVEN the output contains only its initial values.
- WHEN the runner calls the batch entry with length zero.
- THEN no output word changes.

#### Scenario: Short final batch

- GIVEN the frozen case has 116 rows.
- WHEN the runner checks each prefix through length 116.
- THEN it compares all requested words and the entire untouched region.

#### Scenario: Wrong last word

- GIVEN a labeled control changes the last requested word of a nonempty prefix.
- WHEN the runner compares the output with the model.
- THEN it reports the prefix length and word index.

### Requirement: Identify which build vectorized the batch loop
r[vector_batches.loop_evidence]

Vector coverage MUST include a successful optimization record for the named batch loop in the tested build. Correct outputs alone MUST NOT supply that verdict.

#### Scenario: Vectorized build

- GIVEN the vector build matches the model and its record identifies the batch loop.
- WHEN the runner classifies the result.
- THEN it records the vector width and interleave count with the binary identity.

#### Scenario: Scalar control

- GIVEN the scalar control matches every output and has no batch vectorization record.
- WHEN the runner classifies the result.
- THEN it records semantic agreement without vector coverage.

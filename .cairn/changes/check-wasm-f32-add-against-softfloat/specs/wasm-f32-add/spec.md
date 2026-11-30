# Check Wasm f32.add result bits against SoftFloat

## ADDED Requirements

### Requirement: Bind runtime operands and an independent reference
r[wasm_add.bound_inputs]

The profile MUST bind the exact module, binary32 operand words, engine, and SoftFloat configuration. It MUST keep NaN inputs and NaN-producing sums outside the scored set.

#### Scenario: Runtime operands

- GIVEN the module and oracle match their recorded identities.
- WHEN the runner supplies two finite operands as integer bit patterns.
- THEN both sides receive the same exact words without a decimal conversion.

#### Scenario: Out-of-profile sum

- GIVEN an operand is NaN or the operands are infinities with opposite signs.
- WHEN the runner checks admission.
- THEN it reports unsupported and does not score the row.

### Requirement: Compare all 32 result bits
r[wasm_add.result_bits]

An agreement MUST include the expected and observed encodings for the same row. A missing tool or a numeric tolerance MUST NOT supply a pass.

#### Scenario: Halfway ties

- GIVEN the two halfway vectors have lower neighbors of opposite parity.
- WHEN the oracle and engine execute them.
- THEN each result matches its even neighbor bit for bit.

#### Scenario: Subnormal flush or zero sign change

- GIVEN a labeled control replaces a subnormal result with zero or clears the negative-zero sign.
- WHEN the checker compares the result words.
- THEN it reports the exact expected and observed encodings as a mismatch.

#### Scenario: Unavailable comparison

- GIVEN a selected engine or the pinned oracle is absent.
- WHEN the runner prepares the replay.
- THEN it records the missing tool without substituting another result.

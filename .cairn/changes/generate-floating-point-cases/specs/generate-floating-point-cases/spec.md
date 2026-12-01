# Generate floating-point cases

## ADDED Requirements

### Requirement: Generate typed runtime operands
r[fp_cases.generated_words]

The generator MUST bind a version, seed, size, width, opcode, policy and ordered raw operand rows. The validator MUST reject unknown policies, invalid arity and incorrect word widths before execution.

#### Scenario: Reproduce the first slice

- GIVEN a fixed seed and size for Wasm binary32 addition.
- WHEN two clean processes generate the case.
- THEN the case bytes, module bytes and ordered operand rows match.

#### Scenario: Reject a truncated word

- GIVEN a binary64 case contains a binary32 hex word.
- WHEN the reader validates the case.
- THEN the reader rejects it before the oracle or candidate runs.

### Requirement: Bind the independent reference
r[fp_cases.reference]

Each scored row MUST use a verified SoftFloat 3e build at the declared width with round-to-nearest, ties-to-even, and gradual underflow. Exact comparisons MUST use all result bits.

#### Scenario: Observe both widths

- GIVEN each width has negative-zero addition, ties with even and odd retained bits, and a minimum subnormal input plus zero.
- WHEN the runner compares complete results.
- THEN the hand-calculated result words match SoftFloat and each admitted candidate.

#### Scenario: Detect lost information

- GIVEN a labeled control clears the zero sign, flushes a subnormal, or narrows a binary64 sum through binary32.
- WHEN the runner compares each altered result.
- THEN each control fails on its designated operand row.

#### Scenario: Reject stale reference

- GIVEN the executable digest differs from the build record.
- WHEN a run requests that oracle.
- THEN the run reports an invalid reference and scores no rows.

### Requirement: Check the specified NaN set
r[fp_cases.allowed_nan]

The comparator MUST derive the allowed result set from the opcode, operand bits and backend contract before candidate execution. It MUST retain operand payloads and observed words. It MUST NOT use an arbitrary SoftFloat NaN payload as a unique arithmetic reference.

#### Scenario: Accept both allowed signs

- GIVEN opposite infinities produce a NaN under scalar Wasm add.
- WHEN two candidates return canonical quiet NaNs with opposite signs.
- THEN both satisfy the canonical set.

#### Scenario: Check arithmetic payload freedom

- GIVEN a noncanonical NaN operand selects the arithmetic NaN set.
- WHEN a candidate returns a different quiet payload than SoftFloat.
- THEN the row matches and retains both words.

#### Scenario: Reject an illegal result

- GIVEN a canonical-only row returns a noncanonical quiet NaN, or an arithmetic NaN row returns a signaling NaN or infinity.
- WHEN the checker tests set membership.
- THEN each row fails its own predicate.

#### Scenario: Observe exact payloads

- GIVEN a reinterpretation round trip receives a signed signaling NaN.
- WHEN a control quiets the NaN.
- THEN the exact-bit rule rejects the changed payload field.

### Requirement: Separate fused and split contracts
r[fp_cases.fusion]

Each multiply-add case MUST declare `fused` or `split`. The fused oracle MUST round once with mulAdd. The split oracle MUST round after multiplication and again after addition. A backend without that contract MUST NOT supply a result.

#### Scenario: Distinguish two roundings

- GIVEN the two witness triples in the design.
- WHEN each strict path runs at each width.
- THEN the split path yields positive zero and the fused path yields the exact negative square of u.

#### Scenario: Cross the policies

- GIVEN each control returns the result of the other policy on that witness.
- WHEN the checker scores the row under its saved policy.
- THEN both controls fail at both widths.

#### Scenario: Do not invent a fused Wasm operation

- GIVEN a fused case.
- WHEN the runner selects scalar Core Wasm without an exact fused instruction.
- THEN the row reports unsupported rather than substituting two instructions.

### Requirement: Replay and reduce the same disagreement
r[fp_cases.replay]

Replay MUST verify retained artifacts, configuration and reference policy without regeneration. Reduction MUST preserve width, opcode, backend, policy, admissibility and mismatch class. It MUST retain both replay bundles.

#### Scenario: Reduce the sign control

- GIVEN one input row exposes a reproducible lost zero sign.
- WHEN the reducer deletes other rows and simplifies operands.
- THEN a strictly smaller valid case still reproduces the same sign error on replay.

#### Scenario: Reject an unrelated failure

- GIVEN a reduction yields a timeout, unsupported NaN rule or a different fusion policy.
- WHEN the reducer checks failure identity.
- THEN it rejects the candidate and retains the previous witness.

#### Scenario: Replay a legal NaN change

- GIVEN a saved result and a replay result differ only within the same allowed NaN set.
- WHEN replay checks the saved policy against the new raw observation.
- THEN it retains both observations without reporting a mismatch.

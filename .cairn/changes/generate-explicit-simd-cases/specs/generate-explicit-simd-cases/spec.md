# Generate explicit SIMD cases

## ADDED Requirements

### Requirement: Generate bounded explicit programs
r[simd_cases.program]

Each case MUST bind its seed, profile version, inputs, lane shape and instruction sequence. Validation MUST reject invalid selectors, references and bounds before emission.

#### Scenario: Generate reproducible shuffles

- GIVEN one seed and size.
- WHEN two processes generate an i32x4 shuffle case.
- THEN the serialized instructions, ordered inputs and selectors match.

#### Scenario: Reject an invalid selector

- GIVEN a shuffle selector of eight.
- WHEN the reader validates this two-vector i32x4 shuffle.
- THEN validation fails before backend execution.

### Requirement: Compare complete ordered lanes
r[simd_cases.scalar_oracle]

An independent scalar evaluator MUST compute all four lanes with the specified integer rules. Each candidate MUST return every observed lane in order. A partial result MUST NOT supply a numeric verdict.

#### Scenario: Check modular add

- GIVEN one lane holds 0xffffffff and the corresponding addend is one.
- WHEN the vector add executes.
- THEN that lane is zero and all other lanes match their separate scalar values.

#### Scenario: Expose a shuffle defect

- GIVEN the two source vectors hold the distinct lane values zero through seven.
- WHEN a control swaps two selected lanes.
- THEN the comparison identifies the first wrong step and lane.

#### Scenario: Reject incomplete observations

- GIVEN a harness returns only lane zero.
- WHEN the observer validates the output shape.
- THEN it reports incomplete output rather than a match or mismatch.

### Requirement: Execute explicit CLIF and Wasm vectors
r[simd_cases.backends]

The CLIF and Wasm paths MUST emit typed vector operations and execute them on supported targets. Each path MUST retain its own validated artifact, feature settings and observed results. Scalar emulation in the emitter MUST NOT count as explicit vector coverage.

#### Scenario: Check both artifacts

- GIVEN a runtime-input i32x4 add case.
- WHEN the runner verifies CLIF and validates Wasm, then executes each artifact.
- THEN both contain the vector add and return four oracle lanes per step.

#### Scenario: Disable Wasm SIMD

- GIVEN the same module passes validation with SIMD enabled.
- WHEN the validator disables SIMD.
- THEN the runner records the missing feature without a semantic verdict.

#### Scenario: Distinguish validation from execution

- GIVEN the module validates but its engine cannot execute the feature.
- WHEN the runner collects evidence.
- THEN no executed case is counted for that engine.

### Requirement: Attribute native vectorization to the tested loop
r[simd_cases.native_remark]

Native auto-vectorization MUST use a scalar-source loop and a separate scalar control build. A coverage claim MUST bind matching semantics and a passed vectorization remark to that exact loop and build.

#### Scenario: Bind the correct loop

- GIVEN both builds pass all prefix and guard checks.
- WHEN only the optimized build has one valid vectorized remark for the named loop.
- THEN the report records the factor, interleave count, function and source location.

#### Scenario: Reject a nearby remark

- GIVEN two loops share a function.
- WHEN only the other loop has a passed remark.
- THEN the target loop receives no vectorization credit.

#### Scenario: Keep semantics apart

- GIVEN both binaries produce correct words but neither has a matching remark.
- WHEN the runner forms its report.
- THEN semantics pass and no native vectorization is claimed.

#### Scenario: Reject a wrong tail

- GIVEN the optimized build has the exact passed remark.
- WHEN a control changes the first untouched output word.
- THEN the suffix check fails and the remark cannot supply semantic coverage.

### Requirement: Replay and shrink the vector witness
r[simd_cases.reproduction]

Replay MUST verify retained artifact, input and tool identities. Reduction MUST keep the lane shape, backend and failure class. Native vector-loop failures MUST retain exact-loop evidence for the reduced build.

#### Scenario: Shrink a shuffle fault

- GIVEN a saved multi-step case exposes a wrong shuffle lane.
- WHEN the reducer removes unrelated steps and rows.
- THEN a smaller valid case retains the same shuffle and wrong lane on replay.

#### Scenario: Reject scalar substitution

- GIVEN a reduced native program has the same wrong word but no matching loop remark.
- WHEN the reducer checks a vectorized-loop failure.
- THEN it rejects the reduction and keeps the last verified witness.

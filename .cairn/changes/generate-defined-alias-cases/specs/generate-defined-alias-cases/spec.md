# Generate defined pointer alias cases

## ADDED Requirements

### Requirement: Replayable view geometry
r[aliasgen.geometry]

The generator MUST save and validate the complete case. Each view and each access MUST remain inside its declared region.

#### Scenario: Partial overlap

- GIVEN A covers bytes 2 through 9 and B covers bytes 5 through 12.
- WHEN The checker classifies the saved case.
- THEN It identifies partial overlap with five shared bytes. Reversing the views preserves that classification.

#### Scenario: Invalid extent

- GIVEN A four-byte access starts three bytes before the view end, or a saved view endpoint overflows.
- WHEN The checker validates the geometry.
- THEN It rejects the case before source emission or pointer formation.

### Requirement: Defined pointer operations
r[aliasgen.access]

Each emitter MUST use one live initialized allocation, byte-aligned accesses, and sequential operations. It MUST exclude invalid language alias or alignment assumptions.

#### Scenario: Odd offset

- GIVEN A four-byte access starts at an odd offset.
- WHEN C and Rust render the case.
- THEN Both emit byte accesses through pointers derived from the same base. Neither creates a word reference.

#### Scenario: Unsupported access

- GIVEN A document requests a typed pointer cast or a width of three bytes.
- WHEN The validator decodes its instructions.
- THEN It rejects the document without compiling a candidate.

### Requirement: Complete memory observation
r[aliasgen.oracle]

The interpreter MUST compute each return and every final allocation byte from a fresh initial image. Admission MUST compare each complete observation with the interpreter.

#### Scenario: Overlapping write

- GIVEN The fixed 16-byte case stores four bytes at index 3 and loads four at index 5.
- WHEN The checker compares a conforming run.
- THEN The return is `0x08074433`. Bytes 3 through 6 are `11 22 33 44` in hex. All other bytes match the initial image.

#### Scenario: Missing guard

- GIVEN A report omits the last byte but supplies the expected return.
- WHEN The checker compares lengths.
- THEN It records incomplete evidence rather than agreement.

### Requirement: Independent sensitivity controls
r[aliasgen.controls]

The lane MUST retain replay evidence and detect a stale overlapping load and an in-bounds memory-only change independently.

#### Scenario: Clean replay

- GIVEN All retained hashes match the receipt.
- WHEN Both unmodified executables run the saved case again.
- THEN The interpreter and both candidates agree on every return and byte.

#### Scenario: Stale load

- GIVEN One candidate loads B before the store to A.
- WHEN The checker runs the fixed overlap witness.
- THEN It reports `0x08070605` instead of `0x08074433` with no memory difference.

#### Scenario: Guard change

- GIVEN A control flips byte 15 of the observed allocation after the kernel returns.
- WHEN The checker compares the unchanged scalar and final image.
- THEN It reports a memory mismatch at index 15 even though neither view includes that byte.

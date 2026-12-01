# Extend integer width coverage

## ADDED Requirements

### Requirement: Test both extension modes
r[integer_width.narrow_matrix]

The schema 2 suite MUST compare both extensions at each supported narrow width against fixed full-width answers.

#### Scenario: Sign transition

- GIVEN a width of 8, 16, or 32 bits and the largest positive signed operand.
- WHEN a one-step add of one runs under both extensions.
- THEN the sign case sets every upper bit and the zero case clears every upper bit.

#### Scenario: Wrong extension

- GIVEN the same six rows and an emitter that always clears upper bits.
- WHEN the suite compares outputs under the schema 2 checksum rule.
- THEN each sign row differs and each zero row agrees.

### Requirement: Preserve both limbs
r[integer_width.wide_words]

The wide profile MUST preserve both limbs through input, state, save, operation, return, and comparison.

#### Scenario: Carry through save

- GIVEN the value (hi=2, lo=2^64−1).
- WHEN the program adds one, saves the result, and later adds that saved value to zero.
- THEN the result has high limb 3 and low limb 0.

#### Scenario: High input and output controls

- GIVEN two inputs with the same low limb and high limbs 1 and 2.
- WHEN an add-zero program loses the high input or the result decoder drops the high output.
- THEN the comparison rejects each control and names the high limb.

### Requirement: Keep width in replay and reduction
r[integer_width.version]

Replay and reduction MUST keep the width, case interpretation, and failing limb. Old profiles MUST retain their seed maps and result formats.

#### Scenario: Wide replay

- GIVEN a saved wide case with a high-limb difference.
- WHEN the reducer removes unrelated steps and replays the result.
- THEN the result still differs in the high limb under the same wide backend and input witness.

#### Scenario: Old replay and capability gate

- GIVEN saved schema 1 and 2 cases and a wide case for a 64-bit-only backend.
- WHEN the runner dispatches by version.
- THEN the old cases match their retained answers and the wide case reports unsupported without truncation.

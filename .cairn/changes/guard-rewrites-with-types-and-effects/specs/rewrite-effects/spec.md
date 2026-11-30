# Guard local rewrites with types and observable effects

## ADDED Requirements

### Requirement: Derive signatures from both programs
r[rewrite_effects.derived_signature]

The rewrite gate MUST derive type and effect signatures from the bound programs and refuse incompatible or unknown signatures.

#### Scenario: Pure word substitution

- GIVEN both regions have the same word inputs and output and no observable effects.
- WHEN the independent value check also succeeds.
- THEN the gate can admit the replacement for that observation contract.

#### Scenario: Unclassified operation

- GIVEN the candidate labels an unknown operation pure.
- WHEN the gate inspects the actual operation.
- THEN it refuses the replacement regardless of the supplied label.

### Requirement: Preserve visible state and step observations
r[rewrite_effects.preserve_observations]

A rewrite MUST preserve ordered visible effects, their operands, and the observations of the selected case schema.

#### Scenario: Two stores change order

- GIVEN two stores put different words into the same output cell.
- WHEN a candidate reverses the stores but preserves the final accumulator.
- THEN the gate refuses the candidate.

#### Scenario: Cancellation changes observations

- GIVEN two XOR steps cancel under final-word semantics.
- WHEN the same deletion removes observations from a schema 2 checksum.
- THEN the gate does not reuse final-word evidence for the checksum.

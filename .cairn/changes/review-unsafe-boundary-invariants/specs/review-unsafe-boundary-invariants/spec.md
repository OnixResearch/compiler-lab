# Review unsafe operations at their trust boundaries

## ADDED Requirements

### Requirement: Identify each unsafe boundary
r[unsafe_contracts.inventory]

The review MUST assign each owned unsafe operation to a documented boundary with explicit preconditions. Text in fixtures MUST NOT count as a reviewed operation.

#### Scenario: JIT call

- GIVEN a function pointer comes from finalized JIT memory.
- WHEN a reviewer inspects its invocation.
- THEN the local explanation identifies the signature, lifetime, and checks that keep the call valid.

### Requirement: Reject undocumented new sites
r[unsafe_contracts.enforcement]

CI MUST check new owned unsafe blocks for an adjacent safety rationale and public unsafe functions for caller obligations.

#### Scenario: Missing rationale

- GIVEN a new owned unsafe block has no local safety argument.
- WHEN CI checks the supported target.
- THEN the check fails at that site without a crate-wide exception.

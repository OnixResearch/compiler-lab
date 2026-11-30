# Check floating-point records across the C ABI

## ADDED Requirements

### Requirement: Bind both record layouts and both call directions
r[abi_float.records]

The profile MUST identify the four-field and five-field layouts, matching declarations, target, and tools. It MUST test both records as arguments and return values in both directions.

#### Scenario: Pinned host

- GIVEN the target and both record layouts match the profile.
- WHEN ABI Cafe tests the two function signatures.
- THEN the report identifies each checked function in each call direction.

#### Scenario: Different target

- GIVEN the host does not match the manifest target.
- WHEN the runner prepares the comparison.
- THEN it reports the unsupported target without a pass.

### Requirement: Check field values and reject incomplete evidence
r[abi_float.field_checks]

Every function MUST have a completed successful comparison for a pass. A wrong-field control MUST identify a value mismatch after execution.

#### Scenario: Swapped fields

- GIVEN a labeled callee exchanges two distinct returned fields without a signature change.
- WHEN the runner executes the control.
- THEN it reports the differing field and both bit patterns.

#### Scenario: Missing function result

- GIVEN one direction lacks the five-field function result.
- WHEN the runner evaluates the report.
- THEN it refuses a pass despite the aggregate summary.

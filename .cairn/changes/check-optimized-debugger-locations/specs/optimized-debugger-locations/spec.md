# Check optimized debugger locations before local values

## ADDED Requirements

### Requirement: Attribute both optimized stops before value checks
r[debug_locations.attribution]

The O2 cell MUST bind each expected marker to an actual ordered breakpoint hit and a unique matching source frame. Static resolution MUST NOT stand in for live observation.

#### Scenario: Inline location

- GIVEN both requests resolve into a library file and no unique fixture call site identifies them.
- WHEN the checker evaluates the locations.
- THEN it reports unresolved source attribution and does not score local values there.

#### Scenario: Two confirmed stops

- GIVEN each marker has a distinct ordered hit and an unambiguous matching source frame.
- WHEN the checker selects frames for the comparison.
- THEN it records the matched marker and frame for each stop.

#### Scenario: Denied launch

- GIVEN the debugger resolves the breakpoints but cannot start the process.
- WHEN the runner closes the report.
- THEN it records the launch limit without live local observations.

### Requirement: Distinguish unavailable locals from wrong readable values
r[debug_locations.locals]

A local verdict MUST identify its confirmed frame. The cell MUST keep missing values separate from readable values that differ from the frozen contract.

#### Scenario: Unavailable local

- GIVEN the stop and frame match but one local has no readable value.
- WHEN the checker evaluates that local.
- THEN it reports an unavailable local without an incorrect-value claim.

#### Scenario: Wrong expected scalar

- GIVEN both stops match and the signed eight-byte scalar at the second stop reads -32.
- WHEN a control expects the stale first value of -37.
- THEN only that scalar comparison fails with the expected and observed values.

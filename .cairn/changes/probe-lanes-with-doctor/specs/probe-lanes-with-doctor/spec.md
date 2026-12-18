# Probe lanes with doctor

## ADDED Requirements

### Requirement: Bound active checks
r[doctor.probe]

Doctor MUST run a lane only on explicit request. It MUST verify fixture output before it reports pass.

#### Scenario: Accepted control

- GIVEN a selected supported C lane.
- WHEN the compiler builds and runs the fixed fixture within ten seconds.
- THEN verify the expected integer result and record pass.

#### Scenario: Refusal control

- GIVEN a present compiler hangs or returns wrong output.
- WHEN the deadline or result check fails.
- THEN kill the process group on timeout and return a nonzero result.

### Requirement: Report usable evidence
r[doctor.report]

Plain and versioned JSON reports MUST identify lane, stage, resolved tool paths, exact versions, outcome, and remediation.

#### Scenario: Accepted control

- GIVEN the requested toolchain succeeds.
- WHEN doctor emits either format.
- THEN report the same measured versions and fixture result.

#### Scenario: Refusal control

- GIVEN a tool is absent or only present on PATH.
- WHEN doctor reports host state.
- THEN use missing or unprobed, never pass. Name the prerequisite and a documented manual setup command.

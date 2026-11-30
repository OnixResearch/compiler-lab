# Check two protocol branches through Lattice

## ADDED Requirements

### Requirement: Bind an independent protocol contract and the accepted cohort
r[protocol_branches.bound_contract]

The lab MUST freeze the global expectations, channel order, limits, and accepted artifact identities independently of the candidate local traces.

#### Scenario: Compatible projection

- GIVEN a complete global and local bundle matches the pinned Lattice profile.
- WHEN the checker compares the finite projections.
- THEN it records a bounded correspondence result separate from execution.

#### Scenario: Missing local role

- GIVEN one local protocol is absent.
- WHEN the checker inspects the input closure.
- THEN it identifies the missing role and does not report a consumer pass.

#### Scenario: Wrong cohort

- GIVEN a complete bundle uses a schema outside the selected Lattice profile.
- WHEN the driver submits the bundle for intake.
- THEN it records intake refusal rather than a semantic counterexample.

### Requirement: Check both complete branches against the independent obligations
r[protocol_branches.observed_trace]

A consumer pass MUST include complete traces from the real Lattice session for both choices with the expected messages, ownership, and terminal states.

#### Scenario: Both branches complete

- GIVEN the fixture and local adapter are available.
- WHEN the driver executes each branch in a new session.
- THEN the checker accounts for each transfer and confirms the expected final owners on both branches.

#### Scenario: One receive disappears

- GIVEN the bundle identities are valid and a trace claims completion without a prescribed receive.
- WHEN the checker compares the trace with the global branch.
- THEN it rejects the trace and retains the first missing obligation.

#### Scenario: Only one branch ran

- GIVEN one session completes and the other times out.
- WHEN the checker evaluates branch coverage.
- THEN it retains the timeout and does not report a consumer pass.

# Exercise Case semantics with libFuzzer and OSS-Fuzz

## ADDED Requirements

### Requirement: Check bounded cases with a deterministic oracle
r[case_fuzz.target]

The fuzz target MUST reject oversized and invalid inputs before execution. It MUST check valid supported cases without subprocesses or dependence on the clock.

#### Scenario: Valid buffer case

- GIVEN an admitted input describes a supported bounded buffer operation.
- WHEN the target evaluates the case.
- THEN it compares the return and output words with the independent reference.

#### Scenario: Invalid case

- GIVEN the input exceeds a declared limit.
- WHEN the target reads the input.
- THEN it returns without allocating unbounded buffers or evaluating the case.

### Requirement: Distinguish local readiness from service enrollment
r[case_fuzz.service]

The OSS-Fuzz recipe MUST build the same target and retain the corpus license information. A local smoke result MUST NOT imply service acceptance.

#### Scenario: Local build only

- GIVEN the project recipe builds but no upstream service record exists.
- WHEN the project reports integration status.
- THEN it identifies the successful local target without claiming continuous service coverage.

#### Scenario: Registered target

- GIVEN OSS-Fuzz accepts the project recipe and runs the target.
- WHEN a maintainer records enrollment.
- THEN the record identifies the upstream revision, target name, and observed run.

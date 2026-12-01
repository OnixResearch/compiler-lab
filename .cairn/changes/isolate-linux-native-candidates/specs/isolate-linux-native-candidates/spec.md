# Isolate native candidate checks on Linux hosts

## ADDED Requirements

### Requirement: Prove the requested boundary before launch
r[linux_candidate.policy]

The runner MUST verify the effective filesystem and network policy. It MUST NOT run a candidate if the policy is absent.

#### Scenario: Supported runner

- GIVEN a Linux AArch64 runner supplies the declared tools and namespace policy.
- WHEN the runner probes the boundary.
- THEN the evidence identifies the effective policy and the admitted target.

#### Scenario: Unsupported host

- GIVEN the host cannot establish the requested boundary.
- WHEN a user submits assembly.
- THEN the result is unavailable and no candidate stage starts.

### Requirement: Bind candidate execution to the admitted artifact
r[linux_candidate.admission]

Each stage MUST retain its limits and artifact identity. Execution MUST use the admitted ELF bytes and compare all declared results under the selected ABI.

#### Scenario: Wrong result

- GIVEN an admitted test function returns the wrong value for a frozen input.
- WHEN the isolated runner compares its output.
- THEN the report retains the mismatch and does not claim a correct candidate.

#### Scenario: Boundary control

- GIVEN a test runner has a synthetic private file outside its admitted inputs.
- WHEN the boundary controls exercise file access and process cleanup.
- THEN the file remains inaccessible and no owned process survives the deadline.

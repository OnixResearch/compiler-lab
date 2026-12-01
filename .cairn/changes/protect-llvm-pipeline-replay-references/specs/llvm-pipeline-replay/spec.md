# Protect the LLVM pipeline replay reference

## ADDED Requirements

### Requirement: Protect the reference before side effects
r[pipeline_replay.reference]

A replay MUST reject a destination that identifies the reference. It MUST protect the reference from work cleanup and load it before the run.

#### Scenario: Default path collision

- GIVEN the default output identifies the replay receipt.
- WHEN the user starts replay without a separate output.
- THEN the runner refuses before cleanup or publication and the reference digest stays unchanged.

#### Scenario: Same file via another name

- GIVEN an existing symbolic link or hard link identifies the replay receipt.
- WHEN the user selects the link as output.
- THEN the runner refuses that output without a write.

#### Scenario: Reference inside the work tree

- GIVEN work cleanup would remove the replay receipt.
- WHEN the runner checks the paths.
- THEN it refuses the run before cleanup.

### Requirement: Compare the fresh run with the saved observations
r[pipeline_replay.comparison]

A replay with a distinct output MUST use the original parsed reference. Missing held-out work MUST produce a mismatch independently of timing differences.

#### Scenario: Missing multiplication case

- GIVEN the reference includes the held-out multiplication case.
- WHEN the fresh run omits it and writes to a distinct output.
- THEN replay exits with a mismatch for the held-out block and preserves the reference.

#### Scenario: Matching work

- GIVEN the fresh run repeats all recorded work under the same profile.
- WHEN the replay fields agree and only elapsed times differ.
- THEN replay reports agreement without changing the reference.

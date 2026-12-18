# Bisect compiler regressions across versions or commits

## ADDED Requirements

### Requirement: Preserve Rust bisection and select measured compiler builds
r[regression_bisect.adapters]

The search MUST preserve the existing `cargo-bisect-rustc` path. Other adapters MUST use explicit ordered versions or commits and bind each tested compiler to its measured identity.

#### Scenario: Existing Rust search

- GIVEN a supported Rust standalone predicate reproduces and the user supplies Rust date bounds.
- WHEN the existing bisection runs.
- THEN it uses `cargo-bisect-rustc` with the predicate script and retains process and invalid-trial evidence.

#### Scenario: C-family commit path

- GIVEN a user selects an ordered ancestry path with pinned build inputs.
- WHEN the adapter prepares each trial.
- THEN the trace binds the commit to the built executable and records its version.

#### Scenario: Unordered endpoints

- GIVEN two commits have no declared ancestry path.
- WHEN the user requests a commit search.
- THEN the adapter refuses rather than sorting commit hashes.

### Requirement: Verify exact good and bad endpoints
r[regression_bisect.predicate]

The search MUST recheck both endpoints with a frozen predicate and a stable baseline. Wrong endpoints or changed evidence MUST prevent the search.

#### Scenario: Confirmed endpoints

- GIVEN the good endpoint produces the expected vector and the bad endpoint reproduces the frozen wrong vector.
- WHEN fresh endpoint trials agree across repetitions.
- THEN the search records both identities, the reference and the predicate before testing intermediate builds.

#### Scenario: Different failure

- GIVEN the proposed bad endpoint fails during parsing instead of the selected runtime mismatch.
- WHEN endpoint checks finish.
- THEN the search reports an invalid bracket with the parse evidence and no first bad revision.

### Requirement: Retain indeterminate trials and honest intervals
r[regression_bisect.interval]

Incompatible builds, unavailable tools, timeouts and nondeterminism MUST stay distinct from good and bad. An inconclusive interval MUST name its verified bounds and unclassified entries.

#### Scenario: Unique transition

- GIVEN adjacent entries repeatedly meet the good and bad contracts.
- WHEN the bounded search closes.
- THEN it reports the transition on the declared path with per-trial evidence and no root cause claim.

#### Scenario: Unusable midpoint

- GIVEN a midpoint rejects a recorded flag and the next build exceeds the time limit.
- WHEN the search cannot narrow the interval.
- THEN it retains both reasons between the verified bounds without naming a single revision.

#### Scenario: Unstable midpoint

- GIVEN fresh identical trials alternate between the expected and selected wrong vectors.
- WHEN the classifier compares repetitions.
- THEN it marks the entry nondeterministic and refuses a unique transition across it.

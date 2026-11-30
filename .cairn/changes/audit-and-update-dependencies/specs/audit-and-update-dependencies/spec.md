# Audit and update dependencies

## ADDED Requirements

### Requirement: Scan the committed resolution
r[deps.audit]

CI MUST scan the committed Cargo.lock with cargo audit and verify manifest consistency with cargo metadata --locked.

#### Scenario: Accepted control

- GIVEN a daily or pull request scan refreshes RustSec.
- WHEN the locked resolution has no unexcepted finding.
- THEN retain scanner version, database revision, refresh timestamp, lock digest, and results.

#### Scenario: Refusal control

- GIVEN refresh fails, evidence exceeds 24 hours, or the manifest needs a lock update.
- WHEN the gate evaluates the scan.
- THEN fail closed and signal the maintainer.

### Requirement: Expire narrow exceptions
r[deps.exceptions]

Each advisory exception MUST name the advisory, package and version range, owner, rationale, mitigation, review link, and UTC expiry.

#### Scenario: Accepted control

- GIVEN a reviewed exception matches one active finding.
- WHEN the gate evaluates it before expiry.
- THEN report the finding as excepted with the review reference.

#### Scenario: Refusal control

- GIVEN the exception expires or covers a different version.
- WHEN the scan finds an affected package.
- THEN block the gate and name the owner.

### Requirement: Review automatic update proposals
r[deps.updates]

A weekly update service MUST propose Cargo and Actions changes by pull request. It MUST preserve immutable Git revisions and full Actions SHAs.

#### Scenario: Accepted control

- GIVEN a dependency update changes its locked revision.
- WHEN CI passes audit, minimum and stable tests, and pin checks.
- THEN a human reviews upstream changes and the lockfile diff before merge.

#### Scenario: Refusal control

- GIVEN an update uses a mutable ref or lacks approval.
- WHEN the service requests merge.
- THEN branch protection blocks it. No bot can bypass review.

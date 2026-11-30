# Harden CI bootstrap and publication

## ADDED Requirements

### Requirement: Pin external Actions
r[ci.actions]

Every external action and reusable workflow reference MUST use a reviewed full 40-character commit SHA.

#### Scenario: Accepted control

- GIVEN a proposed pin changes.
- WHEN a reviewer verifies upstream ownership and the old-to-new diff.
- THEN record the release label and approve the exact commit.

#### Scenario: Refusal control

- GIVEN any workflow uses a tag or branch.
- WHEN the static policy check examines uses fields.
- THEN reject the change.

### Requirement: Authenticate the installer before execution
r[ci.bootstrap]

The direct Nix installer MUST match a reviewed trusted SHA-256 before any shell executes its bytes.

#### Scenario: Accepted control

- GIVEN the pinned Nix 2.34.7 installer downloads.
- WHEN its bytes match the digest in protected workflow policy.
- THEN execute that same verified file.

#### Scenario: Refusal control

- GIVEN the digest is missing or mismatched.
- WHEN bootstrap checks the temporary file.
- THEN stop before shell execution on Linux and macOS.

### Requirement: Isolate the private publisher
r[ci.release]

Only a separate private publisher job MUST hold contents: write for evidence upload. Build jobs MUST use at most contents: read.

#### Scenario: Accepted control

- GIVEN a trusted protected ref produces allowlisted evidence.
- WHEN a fresh publisher checks private destination, run identity, approved tag, names, sizes, and hashes.
- THEN upload opaque parts without checkout, extraction, or repository code execution.

#### Scenario: Refusal control

- GIVEN a fork, public destination, unknown tag, or changed part reaches the gate.
- WHEN the publisher evaluates eligibility.
- THEN refuse upload. Never pass writer credentials to build code.

### Requirement: Separate issue authority
r[ci.issues]

Only dedicated issue jobs MUST hold issues: write. They MUST NOT build or execute repository or artifact code.

#### Scenario: Accepted control

- GIVEN a trusted campaign result passes schema validation.
- WHEN a fresh issue job renders fixed fields as data.
- THEN create the issue without contents write permission.

#### Scenario: Refusal control

- GIVEN untrusted event data or a credential enters a report.
- WHEN the issue gate evaluates it.
- THEN reject the report without posting or exposing secrets.

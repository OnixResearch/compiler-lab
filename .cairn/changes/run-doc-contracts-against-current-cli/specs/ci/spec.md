# CLI documentation contracts

## ADDED Requirements

### Requirement: Exercise the CLI from the current build
r[ci.docs_current_cli]

The docs job MUST run subprocess contracts against the CLI that Cargo builds for the current checkout and target directory.

#### Scenario: Clean checkout

- GIVEN the checkout has no previous CLI and the target directory is empty.
- WHEN the docs job executes the contracts.
- THEN the subprocess tests run the current CLI without a separate manual build.

#### Scenario: Stale default executable

- GIVEN a stale CLI exists under `target/debug` and Cargo uses a different target directory.
- WHEN a contract starts a subprocess.
- THEN the test ignores the stale CLI and uses the integration target executable.

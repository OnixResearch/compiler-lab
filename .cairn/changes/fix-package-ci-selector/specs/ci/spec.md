# Package selection in CI

## ADDED Requirements

### Requirement: Build the native package
r[ci.package_target]

The package CI job MUST build the exported compiler-lab package for each selected runner.

#### Scenario: Supported native runner

- GIVEN a clean checkout on a Linux or macOS package runner.
- WHEN the package step runs.
- THEN Nix resolves the host compiler-lab derivation and builds it with its declared checks.

#### Scenario: Package check fails

- GIVEN a package library test fails in the sandbox.
- WHEN Nix returns a failure.
- THEN the package job fails even though the selector resolved.

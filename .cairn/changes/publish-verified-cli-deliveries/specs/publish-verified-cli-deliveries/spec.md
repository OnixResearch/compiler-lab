# Publish verified CLI deliveries

## ADDED Requirements

### Requirement: Test the compiler contract
r[deliveries.toolchain]

Cargo rust-version 1.99 MUST declare the minimum. The reproducible build MUST use rust-toolchain.toml channel 1.99.0.

#### Scenario: Accepted control

- GIVEN the committed lockfile.
- WHEN CI explicitly selects 1.99.0 and current stable.
- THEN both jobs build and test with --locked and record rustc -Vv.

#### Scenario: Refusal control

- GIVEN either compiler rejects a dependency.
- WHEN CI evaluates release eligibility.
- THEN block publication without regenerating the lockfile.

### Requirement: Verify named archives
r[deliveries.native]

Every native archive MUST identify OS, architecture, minimum runtime, build profile, release revision, and SHA-256.

#### Scenario: Accepted control

- GIVEN a fresh named host without Nix or checkout.
- WHEN it verifies and extracts the release archive.
- THEN the CLI prints its version and replays a bundled core fixture with expected output.

#### Scenario: Refusal control

- GIVEN a checksum differs or a loader dependency is absent.
- WHEN the target gate runs.
- THEN withhold that target and its support claim.

### Requirement: Verify the common-lane image
r[deliveries.image]

Publish a linux/amd64 OCI image by digest with pinned base, compiler inputs, CLI revision, and lane manifest. The release MUST identify exact compiler versions.

#### Scenario: Accepted control

- GIVEN a clean Docker host.
- WHEN it pulls the digest and runs offline smoke fixtures.
- THEN the C, C++, and JavaScript probes produce the expected `42` result on this image.
- AND the Rust, Zig, CLIF, and Wasm lanes stay host prerequisites.

#### Scenario: Refusal control

- GIVEN a compiler only prints its version.
- WHEN image verification checks the fixture.
- THEN withhold the common-lane tag and digest announcement.

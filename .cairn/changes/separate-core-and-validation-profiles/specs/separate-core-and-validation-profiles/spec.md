# Separate core and validation profiles

## ADDED Requirements

### Requirement: Measure before the split
r[profiles.baseline]

Before any split, both default and minimal builds MUST record resolved dependency graphs, cold build time, disk cost, and executable size.

#### Scenario: Accepted control

- GIVEN an unchanged revision.
- WHEN default and --no-default-features release builds finish.
- THEN record feature edges, package counts, target bytes, binary bytes, host, and timing samples.

#### Scenario: Refusal control

- GIVEN a warm target.
- WHEN measurement starts.
- THEN reject the sample.

### Requirement: Preserve core operations and bundles
r[profiles.core]

Core MUST retain generate, compare, reduce, replay, and supported CLIF, Rust, C, C++, Zig, and Wasm lane-operation pairs.
A disabled validation command MUST exit with code 2 and name its required feature.
Replay MUST keep the saved configuration and report schema under both profiles.

#### Scenario: Accepted control

- GIVEN an old core bundle.
- WHEN core replays its supported lane.
- THEN preserve schema and result semantics.

#### Scenario: Refusal control

- GIVEN a disabled optional check.
- WHEN core reads its bundle.
- THEN identify the optional profile without rewriting the bundle. Advertise supported operations in help and capabilities.

### Requirement: Classify commands and receipts
r[profiles.inventory]

The inventory MUST reconcile actual dispatch with every tracked directory under `validation/`.
It MUST record each directory scope as core, optional, mixed, external, or unmatched.

#### Scenario: Accepted control

- GIVEN multiple directories serve one command.
- WHEN the inventory joins their paths.
- THEN record the shared handler and profile.

#### Scenario: Refusal control

- GIVEN validation/cuda_frontends/receipt.json records blocked without execution.
- WHEN core selects its inputs.
- THEN retain this receipt in optional evidence only. Do not invent a command or a per-folder plugin.

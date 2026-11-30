# Separate core and validation profiles

## Why

[Cargo.toml](../../../Cargo.toml) selects SpaceWasm by default. Other validation dependencies remain unconditional.

## What Changes

Measure both current graphs before changing feature defaults. Split optional checks by shared dependency cost and command use. See the [contract](specs/separate-core-and-validation-profiles/spec.md), [design](design.md), and [tasks](tasks.md).

## Impact

Core users retain supported CLIF, Rust, C, C++, Zig, and Wasm lanes. External compilers remain host prerequisites.

## Out of Scope

Do not turn each receipt directory into a plugin.

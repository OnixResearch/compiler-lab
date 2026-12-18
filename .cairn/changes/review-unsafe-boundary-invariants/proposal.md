# Review unsafe operations at their trust boundaries

## Why

The [JIT](../../../src/engine.rs) documents signature and lifetime assumptions. The [process adapter](../../../src/process.rs) and [coverage runtime](../../../src/coverage_runtime.rs) also use unsafe operations.

## What Changes

Inventory actual unsafe blocks, unsafe functions, FFI declarations, and generated code separately. Document the caller and callee obligations and enforce review of new sites.

## Impact

Reviewers can check a local safety argument against the code that establishes its preconditions. A count of lines containing `unsafe` does not measure safety.

## Out of Scope

No cosmetic comment on every matching line. No claim that a comment, lint, or clean test proves memory safety.

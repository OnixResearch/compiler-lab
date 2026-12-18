# Execute generated target cases with QEMU

## Why

The [target adapter](../../../src/validation/target.rs#L325-L389) compiles one fixed Rust fixture. Its emulator mode can launch two binaries. The [target contract](../../../docs/validation.md#targets) separates execution from compilation. Neither a cross-build nor the fixed probe shows a generated case on a guest.

## What Changes

Extend `validate target` with an opt-in saved-case input and three pinned Linux user-mode profiles. Execute the reference and candidate for each target. Check each result against the case oracle and a guest byte-order witness.

## Impact

Add target manifests, generated drivers, and stage evidence. Keep the current bounded fixture, mode defaults, command syntax, and pilot records unchanged.

## Out of Scope

Do not claim native hardware coverage, kernel emulation, throughput, or support for arbitrary guest binaries.

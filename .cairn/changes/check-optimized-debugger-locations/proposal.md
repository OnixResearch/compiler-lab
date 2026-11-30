# Check optimized debugger locations before local values

## Why

The [debugger fixture](../../../src/validation/debugger.rs#L16-L45) uses O0. In a local rustc 1.99.0 probe, LLDB resolved the O0 markers to fixture lines 11 and 14. At O2, both locations mapped to `hint.rs:491`. The host denied launch permission, so the probe supplied no live values.

## What Changes

Add an opt-in O2 cell beside the unchanged O0 check. Attribute each live stop to the expected source frame before comparing its variables.

## Impact

Reports distinguish a moved breakpoint, an unavailable local, and an incorrect readable value. A host without debugger launch permission cannot supply live value evidence.

## Out of Scope

Only the existing Rust fixture, its two source markers, and the LLDB SB driver. No broad optimized-debug guarantee or relaxation of the O0 frame contract.

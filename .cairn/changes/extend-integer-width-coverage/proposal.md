# Extend integer width coverage

## Why

[Case schema 2](../../../docs/architecture.md#case-schema-2) already has narrow operations at 8, 16, and 32 bits. Its wide hint changes the intermediate calculation, not the result width. [Case inputs](../../../src/case.rs#L55-L65) and [machine state](../../../src/evaluator.rs#L284-L291) still use 64-bit words.

## What Changes

Add a fixed extension matrix for schema 2. Add an opt-in case version with 128-bit operands, live state and results. Compare both result limbs for each input.

## Impact

Keep old case files, output shapes, and seed mappings. Add the new width to the interpreter, Rust emitter, capability checks, replay, and reduction. Report actual coverage by width and extension mode.

## Out of Scope

Do not reinterpret a schema 2 wide hint as a 128-bit input. Do not claim native 128-bit instructions or support from every backend.

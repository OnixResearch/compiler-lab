# Generate defined pointer alias cases

## Why

The [bounded-buffer profile](../../../docs/architecture.md#case-language) loads from separate input words and stores into output words. Its expected vector contains the return and all output words. It cannot express a store through one pointer followed by a load through an overlapping pointer. The [generator](../../../src/case.rs#L1588-L1636) selects indices within the two separate regions.

## What Changes

Add an opt-in `defined-alias-bytes-v1` case family. Generate two views into one initialized byte array. Run the same ordered operations through C and Rust pointer arguments. Compare the return and the complete array with a byte interpreter.

## Impact

Use a separate case tag, emitter, and receipt. Keep schema 1, schema 2, their expected vectors, and the [distinct-buffer native contract](../../../src/native_candidate.rs#L424-L437) unchanged. The [pointer allocation fixture](../../../src/validation/memory_fixtures/pointer_allocation.rs) shows the single-allocation discipline. It does not test partially overlapping views.

## Out of Scope

Exclude invalid pointers, allocator reuse, races, volatile memory, pointer-to-integer conversions, and typed unaligned dereferences. Do not classify undefined programs as compiler disagreements. Leave the existing memory-model fixtures unchanged.

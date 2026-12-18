# Check native vector loops and their tails

## Why

The [C harness](../../../src/case.rs#L639-L649) calls the scalar function and prints each result separately. A local batch probe let Clang 21.1.8 vectorize the loop across rows. Output agreement alone did not distinguish the vector build from the scalar control.

## What Changes

Add an opt-in Clang batch profile for one fixed scalar case. Check all prefix lengths against the model. Bind the compiler’s vectorization record to the batch loop.

## Impact

The lab can check vector code and short final batches without a new case schema, device, or array compiler. Keep the ordinary scalar call boundary.

## Out of Scope

One unsigned integer map on distinct buffers. No performance claim, parallel reduction, floating-point arithmetic, or claim about a specific machine instruction on each input.

# Check Wasm f32.add result bits against SoftFloat

## Why

The [case language](../../../docs/architecture.md#case-language) uses 64-bit integer words. Agreement between Wasm engines alone cannot distinguish correct rounding from a shared mistake. [Berkeley SoftFloat](https://www.jhauser.us/arithmetic/SoftFloat.html) supplies an independent software reference for binary32 addition.

## What Changes

Add a separate opt-in Wasm profile for one scalar `f32.add` on runtime operands. Compare the raw 32-bit result with pinned SoftFloat. Exclude NaN cases before execution.

## Impact

The profile adds a bit-level check for signed zero, ties, and subnormals without changing integer case schemas. Record each selected engine separately.

## Out of Scope

Only non-NaN binary32 addition results. No other operation, NaN payload policy, exception-flag comparison, relaxed SIMD, fast math, or performance claim.

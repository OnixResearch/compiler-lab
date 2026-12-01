# Generate explicit SIMD cases

## Why

The [case language](../../../docs/architecture.md#case-language) has scalar integer instructions. The [native batch pilot](../../../docs/validation.md#native-vector-loops-and-tails) tests a scalar-source map and checks a Clang loop remark. It does not generate explicit vector operations. Those two forms of evidence answer different questions.

## What Changes

Add a seeded, opt-in i32x4 case profile. Compare verified Cranelift vector IR and validated Wasm SIMD against a scalar lane model. Separately test native auto-vectorization of eligible scalar-source maps. Bind each native claim to the exact loop and executed build.

## Impact

Add separate paths beside the [CLIF builder](../../../src/engine.rs) and [Wasm emitter](../../../src/wasm.rs). Use the exact-loop classifier pattern in [remarks.py](../../../validation/native_vector_batches/remarks.py). Keep schemas 1 and 2 and the pilot receipts unchanged.

## Out of Scope

No timing, speedup estimate, universal SIMD support or machine instruction count claim. Exclude relaxed SIMD, floating-point lanes, scalable widths, intrinsic benchmarks and unbounded memory.

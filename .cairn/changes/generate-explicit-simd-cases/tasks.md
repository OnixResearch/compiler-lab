# Tasks

## Phase 1: Implementation

- [x] [serial] Add a separate bounded codec, generator and validator for the i32x4 instruction set. r[simd_cases.program]
- [x] [serial] Add the independent scalar evaluator and strict step-by-lane observation parser. r[simd_cases.scalar_oracle]
- [x] [serial] Add verified Cranelift vector IR and Core Wasm SIMD emission with bounded execution and per-target capability checks. r[simd_cases.backends]
- [x] [serial] Add the scalar-source map projection, native batch harness, two build modes and exact-loop remark binding. r[simd_cases.native_remark]
- [x] [serial] Store exact artifacts and observations. Add a type-aware reducer and identity checks for native optimization records. r[simd_cases.reproduction]

## Phase 2: Verification

- [x] [serial] Freeze seed fixtures and test operation, index, shape and size bounds. r[simd_cases.program]
- [x] [serial] Test lane order, wrap, signed masks, repeated shuffle selectors, nonuniform bit selection and truncated output. r[simd_cases.scalar_oracle]
- [x] [serial] Inspect emitted vector operations, execute each adapter and test disabled features, missing engines and malformed modules. r[simd_cases.backends]
- [x] [serial] Test the correct remark, wrong-loop remark, duplicate remark, absent remark and tail corruption. Report semantics separately. r[simd_cases.native_remark]
- [x] [serial] Replay original and reduced cases without regeneration. Reject other lane faults, tool drift and stale loop evidence. r[simd_cases.reproduction]

Local evidence:
- The pinned release driver built against Cranelift 0.137.0, Wasmtime 50.0.0, wasmparser 0.261.0, and wasm-encoder 0.261.0.
- Eighteen tests passed on arm64 macOS with Clang 21.1.8.
- The controls cover lane order, wrap, signed masks, repeated selectors, nonuniform words, truncated output, disabled features, missing engines, malformed modules, and tool identity drift.
- Native tests cover the exact loop remark, the wrong loop, duplicate and absent remarks, tail corruption, and stale records.
- Original and reduced bundles replay without regeneration. The reducer rejects a changed backend, class, operation, or lane.
- No result from another host or ISA is claimed.

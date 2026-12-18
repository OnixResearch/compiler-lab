# Tasks

## Phase 1: Implementation

- [x] [serial] Add the separate case codec, bounded generator and runtime integer-bit Wasm exports. Keep scalar generation unchanged. r[fp_cases.generated_words]
- [x] [serial] Extend the pinned oracle recipe and driver to both widths. Check exact word transport, state, recipe and binary identity. r[fp_cases.reference]
- [x] [serial] Implement exact, canonical-NaN and arithmetic-NaN predicates at both widths. Reject unsupported contracts without a verdict. r[fp_cases.allowed_nan]
- [x] [serial] Add f32/f64 split and explicitly fused candidate paths with separate capability gates and separate SoftFloat calls. r[fp_cases.fusion]
- [x] [serial] Store immutable cases, emitted bytes, policies, raw rows and tool identities. Add predicate-preserving reduction and replay. r[fp_cases.replay]

## Phase 2: Verification

- [x] [serial] Freeze seed fixtures for each profile. Test deterministic order, maximum bounds, invalid sizes, widths and arities. r[fp_cases.generated_words]
- [x] [serial] Check tie, infinity, overflow, signed-zero and subnormal vectors at both widths. Apply precision, sign, flush and stale-build controls. r[fp_cases.reference]
- [x] [serial] Test both signs, canonical-only violations, signaling inputs and outputs, exact payload transport and different legal payloads. r[fp_cases.allowed_nan]
- [x] [serial] Check both policy witnesses at both widths. Switch each policy in a labeled control. Reject an unsupported fused backend. r[fp_cases.fusion]
- [x] [serial] Replay originals and reductions with no generator. Test identity drift, lawful NaN variation and substitution of a process failure. r[fp_cases.replay]

# Tasks

## Phase 1: Implementation

- [x] [serial] Bind the module, raw input corpus, SoftFloat build and rounding mode. Add explicit NaN admission checks. r[wasm_add.bound_inputs]
- [x] [serial] Run the bit-preserving export on each selected engine. Compare exact words and retain per-engine results and replay identities. r[wasm_add.result_bits]

## Phase 2: Verification

- [x] [serial] Check runtime input identity, changed oracle settings, NaN operands, and opposite infinities. Confirm that finite overflow remains in scope. r[wasm_add.bound_inputs]
- [x] [serial] Verify the hand-checked vectors. Reject the flush and sign controls, exercise an absent engine, and replay the pinned module. r[wasm_add.result_bits]

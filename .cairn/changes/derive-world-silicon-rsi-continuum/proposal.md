# Change: Derive-the-World Wave 14 — Hardware-Qualified AI, Weight-Space & Non-Replayable RSI Commits

## Why

Recursive self-improvement (RSI), model fine-tuning, and custom GPU kernel optimization are notoriously non-reproducible: silently re-used evaluation sets leak overfitting, LoRA/skill deltas interfere destructively in weight space, and CUDA kernel patches silently break numerical accuracy outside narrow shapes.

Remote commits across the four AI/hardware labs now provide the exact primitives to make **model weights, CUDA kernels, and scientific evaluations purely functional derivations**:

1. **`OnixResearch/compiler-lab` (`ba39e32b`, `fbeb5d4f`, `28431bb3`, `9abe8017`, `0e2f1180`)**:
   - `sm_121a` MXFP8 small-M CUDA-graph qualification gates (`M<=8, N*K<=8388608`, `ba39e32b`, `fbeb5d4f`).
   - Exhaustive **65,536-pair bit-exact FP8+UE8M0→BF16** Engram qualification (`28431bb3`, lock-free atomic work stealing `1c97a8bd`).
   - Batch Lean 4 verification + `rustc --emit=mir` exporter for `vein-equiv` (`9abe8017`) and persistent Lean server (`0e2f1180`).
2. **`OnixResearch/inference-lab` (`745bf07`, `059e722`, `01f8585`, `6be40c1`)**:
   - `PhysicalHardware` RoCEv2 collective sweep ingestion and Pareto selector (`745bf07`).
   - **`theta_lineage_screen --verify-lineage` & delta-composition gate** (`01f8585`) plus `--verify-live-serve` with negative controls (`6be40c1`).
3. **`OnixResearch/environment-lab` (`ac82e7a`, `199595d`, `e2a873d`)**:
   - Native K=4 Tier-4 `python-algo-t4` **blind single-use lockboxes** emitting typed `E_LOCKBOX_REPLAY_REFUSED` on any replay attempt + atomic multi-arm grading.
4. **`OnixResearch/rsi-lab` (`rwkv-clm`, `bd44e389`, `9789cfbe`, `f695930b`)**:
   - Preregistered & frozen **Qwen4-RoutedSkill-RSI-v11** (`4-turn Stage-B + stabilized Arm-C + EVAL_TIER4_24 + python-algo-t4`, following Sprint 70 v10c's `+5W:2L` vs `frozen_G0`), `rsi-compiler`, `rsi-governance`, `rsi-runner`, `rsi-sim`, and OOD shrinkage in the weight-space hypernet (`f695930b`).

## What Changes

Bind all four labs into Wave 14 (**Silicon-to-RSI Derivation Continuum**):
- Model checkpoints and routed-skill deltas become witnessed functional derivations keyed by `(parent_theta_blake3, prereg_recipe_blake3, lockbox_receipt, sm121a_kernel_receipt, rocev2_pareto_receipt)`.
- Weight-space delta composition is gated by `inference-lab`'s `theta_lineage_screen --verify-lineage` + `rwkv-clm`'s OOD shrinkage invariant.
- Scientific promotion is cryptographically gated on an unconsumed `environment-lab` single-use blind lockbox (`LOCKBOX_SINGLE_USE=UNCONSUMED_VERIFIED`; any replay emits `E_LOCKBOX_REPLAY_REFUSED` and fails closed).
- Serving promotion is bound to `compiler-lab`'s `sm_121a` MXFP8 CUDA-graph and 65,536-pair FP8→BF16 bit-exact qualification receipts.

## Impact

- Upstream dependencies in `compiler-lab`: `add-cargo-crate-mir-and-persistent-lean-server`, `reuse-local-content-addressed-proof-inputs`, `require-noble-wrong-fold-refutation`.
- Downstream consumers: `OnixResearch/kiln` (`derive-world-silicon-rsi-continuum`, `derive-world-wave14-silicon-rsi.ncl`, `derive-world-master.ncl`), `OnixResearch/inference-lab`, `OnixResearch/environment-lab`, `OnixResearch/rsi-lab` (`rwkv-clm`), `onixcomputer/onix-core`.

# Design: Wave 14 — Hardware-Qualified AI, Weight-Space & Non-Replayable RSI Commits

## Purely Functional Model & Scientific Commit Equation

```text
theta_commit_{t+1} = H_rsi(
    parent_theta_blake3,
    preregistered_rsi_recipe_blake3,     # frozen Qwen4-RoutedSkill-RSI-v11 manifest
    theta_lineage_composition_receipt,   # inference-lab --verify-lineage + OOD shrinkage
    single_use_blind_lockbox_receipt,    # environment-lab python-algo-t4 (non-replayable)
    silicon_kernel_qualification_receipt # compiler-lab sm_121a MXFP8 + 65536 FP8->BF16 + RoCEv2 Pareto
) -> (new_theta_digest, lockbox_consumed_tombstone, live_serve_qualification_verdict)
```

## Four Hard Gates

1. **Silicon Kernel Qualification (`compiler-lab`)**:
   - `extensions/mxfp8_small_m/qualify.py` enforces CUDA-graph narrow-weight dispatch (`M<=8, N*K<=8388608`).
   - `extensions/engram_fast/qualify.py` verifies exhaustive 65,536-pair bit-exact FP8+UE8M0→BF16 parity.
   - `src/validation/vein_equiv.rs` + `vein_mir.rs` keep Rust MIR→Lean 4 equivalence proofs content-addressed and reusable.
2. **Weight-Space Commutative Composition (`inference-lab` + `rwkv-clm`)**:
   - `theta_lineage_screen --verify-lineage` verifies delta-composition safety across routed-skill/LoRA branches; `rwkv-clm` enforces clean OOD shrinkage on zero-overlap query vectors (`f695930b`).
   - `spark-rdma-tp --input` binds physical RoCEv2 Pareto sweeps and `--verify-live-serve` negative controls.
3. **Cryptographic Anti-Overfitting Lockbox (`environment-lab`)**:
   - Every RSI promotion consumes a single-use blind `python-algo-t4` lockbox token (`LOCKBOX_SINGLE_USE=UNCONSUMED_VERIFIED`).
   - Re-evaluating against an already-used lockbox fails closed with `E_LOCKBOX_REPLAY_REFUSED`, making silent p-hacking structurally impossible in the derivation DAG.
4. **Preregistered RSI Governance (`rwkv-clm`)**:
   - `rsi-governance` freezes the preregistration manifest before Stage-B training and pairs observed paired-comparison receipts (`all_paired_comparisons`) against `frozen_G0`.

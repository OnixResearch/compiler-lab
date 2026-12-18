# Hardware-Qualified AI, Weight-Space & Non-Replayable RSI Commits Specification

## Purpose

Defines the silicon kernel qualification, weight-space delta-composition lineage, single-use blind lockbox anti-overfitting, and preregistered RSI commit contracts for Derive-the-World Wave 14.

## Requirements

### Requirement: Single-Use Blind Lockbox Anti-Overfitting Gate
Every Wave 14 RSI promotion derivation MUST carry an unconsumed `environment-lab` blind lockbox receipt (`LOCKBOX_SINGLE_USE=UNCONSUMED_VERIFIED`) and MUST fail closed with `E_LOCKBOX_REPLAY_REFUSED` if a lockbox is replayed.

#### Scenario: Replayed lockbox blocks RSI promotion
- **GIVEN** an RSI candidate attempting to grade against a previously consumed `python-algo-t4` blind lockbox
- **WHEN** `environment-lab` evaluates the candidate
- **THEN** grading fails closed with `E_LOCKBOX_REPLAY_REFUSED` and the Wave 14 Lattice `Condition` gate halts promotion.

### Requirement: Silicon-Qualified Kernel Binding
Model serving derivations MUST bind their serving artifact digest to `compiler-lab` `sm_121a` MXFP8 small-M CUDA-graph (`M<=8, N*K<=8388608`) and exhaustive 65,536-pair bit-exact FP8+UE8M0→BF16 qualification receipts plus `inference-lab` `PhysicalHardware` RoCEv2 Pareto receipts.

#### Scenario: Unqualified kernel dispatch shape fails closed
- **GIVEN** a serving dispatch violating the proven `M<=8, N*K<=8388608` CUDA-graph regime or failing bit-exact FP8→BF16 parity
- **WHEN** `compiler-lab` qualification runs
- **THEN** qualification fails and blocks `WAVE14_VERDICT=PASS`.

### Requirement: Weight-Space Delta Composition & Preregistered Lineage
Composed model/skill deltas MUST pass `inference-lab` `theta_lineage_screen --verify-lineage`, `rwkv-clm` OOD shrinkage checks, and `rsi-governance` frozen preregistration verification before promotion.

#### Scenario: Unpreregistered or conflicting theta delta is rejected
- **GIVEN** a composed weight-space delta failing `--verify-lineage` or lacking a matching frozen preregistration manifest
- **WHEN** Wave 14 verifies the candidate
- **THEN** promotion is denied and the candidate is quarantined from the main model lineage.

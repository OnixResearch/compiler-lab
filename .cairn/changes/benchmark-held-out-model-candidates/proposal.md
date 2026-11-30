# Compare frozen candidates on a held-out leaderboard

## Why

The [comparison ledger](../../../src/native_candidate/comparison.rs) already freezes one final source before private scoring. It does not define a common corpus, compiler baseline, or ranking rule across models.

## What Changes

Add a versioned protocol and an offline scorer for retained submissions. Report first and final private correctness separately. Rank eligible artifacts against a named Clang `-O2` baseline on one host and ABI.

## Impact

Reuse the [comparison reports](../../../docs/results.md#native-feedback-and-score-reports), isolation checks, and model-free replay. Keep the existing single-case reports and optional batch telemetry. A leaderboard cell adds stricter evidence checks.

## Out of Scope

No model invocation, new measurement, historical speedup, cross-host ranking, or universal correctness claim. This is not the [historical artifact replay](../replay-inference-lab-learned-compiler-baselines/proposal.md).

# Tasks

## Phase 1: Implementation

- [x] [serial] Add a versioned baseline and search record with disjoint target gains, stable witness order, and separate evaluation counts. r[witness_execution.saved_baseline]
- [x] [serial] Build capped child batches. Bind their parent and configuration, compare complete outputs, and retain execution evidence for replay. r[witness_execution.backend_evidence]

## Phase 2: Verification

- [x] [serial] Check the seed 1 regression and a duplicate candidate. Confirm that old search records still replay under the original profile. r[witness_execution.saved_baseline]
- [x] [serial] Replay the wrong-arm mismatch without a search. Check a buffer-only mismatch, a full parent, an exhausted budget, and an unavailable backend. r[witness_execution.backend_evidence]

Nine native tests passed for the baseline, separate budgets, and exact child replay.

# Tasks

## Phase 1: Implementation

- [x] [serial] Pin the Ruler adapter and the scalar grammar. Publish the structural split and immutable experiment manifest. r[rewrite_discovery.frozen_split]
- [x] [serial] Run all four strategies with the declared cost. Bind both LLVM modules to each comparison result. r[rewrite_discovery.checked_win]

## Phase 2: Verification

- [x] [serial] Reject an overlapping family or a changed rule manifest before scoring. r[rewrite_discovery.frozen_split]
- [x] [serial] Check a strict win, an unchanged result, a refuted rule, and a missing checker. Retain the complete denominator. r[rewrite_discovery.checked_win]

Five tests passed. Alive2 verified both directions for two local strict wins. Ruler revision 7ed456d found one training-only rule with Z3 4.16.0. The manifest pins the adapter, the grammar, the split, and the report hash. The experiment ran again on the held-out cases. Two checked wins remain.

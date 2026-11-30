# Tasks

## Phase 1: Implementation

- [x] [serial] Bind the accepted producer cohort, role map, independent global expectations, channel rules, and finite budgets. Check the local projections. r[protocol_branches.bound_contract]
- [x] [serial] Connect the pinned Lattice library driver and local adapter. Retain both sessions, event identities, and the first divergence in replayable form. r[protocol_branches.observed_trace]

## Phase 2: Verification

- [x] [serial] Check a compatible bundle, a missing local protocol, and a refused schema without promotion to execution evidence. r[protocol_branches.bound_contract]
- [x] [serial] Run both choices. Check a wrong label, a missing receive in a complete trace, and a timeout before completion. r[protocol_branches.observed_trace]

The capture at `validation/lattice_branches/capture` matches both branches.
The checker reports `snapshot_match` for the model and `match` for each trace.
Eleven projection and trace controls passed. Four normalizer controls passed.
The record is in `validation/lattice_branches/attempt.md`.

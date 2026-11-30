# Tasks

## Phase 1: Implementation

- [x] [serial] Bind the contract and private split. Limit proposals to typed terms and enforce the public feedback boundary. r[candidate_search.fixed_contract]
- [x] [serial] Add bounded proposer and enumeration modes. Record immutable attempts, seal final terms, and replay without the proposer. r[candidate_search.final_once]

## Phase 2: Verification

- [x] [serial] Compare equal-budget strategies. Check evaluator drift and isolation of private input records. r[candidate_search.fixed_contract]
- [x] [serial] Check valid improvement, incorrect low cost, duplicate attempts, and a second final request. Replay both sealed candidates. r[candidate_search.final_once]

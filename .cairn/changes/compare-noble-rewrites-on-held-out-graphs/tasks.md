# Tasks

## Phase 1: Implementation

- [ ] [serial] Define a separate frozen Noble contract with graph family IDs, strategy pins, budgets, tool identities, and workload. r[noble_quality.frozen_graphs]
- [x] [serial] Consume each producer bundle, check the distinct relations, and compare eligible code and timing evidence in graph ID order. r[noble_quality.checked_code]

## Phase 2: Verification

- [x] [serial] Exercise equal budgets, family overlap, and changed source digests. Preserve the original #107 contract. r[noble_quality.frozen_graphs]
- [ ] [serial] Replay the control fold, a wrong fold, and both held-out strategies. Check missing relations, identical bytes, and overlapping times. r[noble_quality.checked_code]

Four tests passed. Archive controls bind both strategies, exact endpoints, equal limits, and the original fold. The live producer export stays open.

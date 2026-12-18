# Tasks

## Phase 1: Implementation

- [x] [serial] Bind a common fixture and inventory. Add a versioned mapping for definitions, instances, direct calls, and supported spans. Retain raw records. r[octet_facts.bound_projection]
- [x] [serial] Compare each revision with the expected facts and emit a sorted difference report with explicit coverage and tool outcomes. r[octet_facts.upgrade_drift]

## Phase 2: Verification

- [x] [serial] Check the generic instance and module-qualified call identity. Refuse a changed source or MIR phase. r[octet_facts.bound_projection]
- [x] [serial] Run the baseline and candidate. Remove the required call, omit a shard, and exercise an unavailable collector. r[octet_facts.upgrade_drift]

Eleven controls passed. The pinned Octet schema reports typed HIR facts. It does not supply optimized MIR call edges or concrete instances. A qualified lab pair for rustc 1.99.0 and 1.99.1 is retained at `validation/octet_facts/attempt.md`. The Octet collector is unavailable at the pinned revision because the runner executable is absent.

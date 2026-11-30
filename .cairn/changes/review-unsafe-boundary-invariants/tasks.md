# Tasks

## Phase 1: Implementation

- [x] [serial] Inventory compiled sites by target and audit JIT, FFI, process, and coverage preconditions. r[unsafe_contracts.inventory]
- [x] [serial] Add scoped lint checks and document the review process for target-specific sites. r[unsafe_contracts.enforcement]

## Phase 2: Verification

- [x] [serial] Inspect one site from each boundary and verify that its stated preconditions hold. r[unsafe_contracts.inventory]
- [x] [serial] Check an undocumented block and a documented operation with its relevant behavior test. r[unsafe_contracts.enforcement]

The inventory and site review are in [design.md](design.md).
The Clippy control, two process tests, and two JIT tests passed on arm64 macOS.
The compiled coverage check and the instrumented Linux job remain CI gates, not local evidence.

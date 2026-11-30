# Tasks

## Phase 1: Implementation

- [x] [serial] Adapt the syntax-only and equation-aware tools to the same pure grammar and training split. Freeze the resulting libraries. r[library_learning.total_cost]
- [x] [serial] Implement the shared encoder and capture-free expander. Bind nonidentical expansions to pair evidence. r[library_learning.total_cost] r[library_learning.expansion]

## Phase 2: Verification

- [ ] [serial] Measure no-library, syntax-only, and equation-aware totals on the frozen holdout. Include the expensive helper control. r[library_learning.total_cost]
- [x] [serial] Check an exact expansion, an incorrect subtraction, and an inconclusive pair result. r[library_learning.expansion]

Seven controls passed. The no-library holdout costs 241 bytes. The comparison needs pinned Stitch and Babble tools and a qualified pair checker.

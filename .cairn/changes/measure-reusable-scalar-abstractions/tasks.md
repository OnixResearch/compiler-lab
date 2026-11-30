# Tasks

## Phase 1: Implementation

- [x] [serial] Adapt the syntax-only and equation-aware tools to the same pure grammar and training split. Freeze the resulting libraries. r[library_learning.total_cost]
- [x] [serial] Implement the shared encoder and capture-free expander. Bind nonidentical expansions to pair evidence. r[library_learning.total_cost] r[library_learning.expansion]

## Phase 2: Verification

- [x] [serial] Measure no-library, syntax-only, and equation-aware totals on the frozen holdout. Include the expensive helper control. r[library_learning.total_cost]
- [x] [serial] Check an exact expansion, an incorrect subtraction, and an inconclusive pair result. r[library_learning.expansion]

Seven controls passed. The no-library holdout costs 241 bytes. Pinned Stitch and Babble tools and a qualified pair checker were supplied. Stitch and Babble each freeze one definition. Both holdout totals are 147 bytes against a 241 byte baseline. Both checked wins carry learning credit. Every holdout expansion was exact. The equation-aware library equals the syntax-only library on this corpus.

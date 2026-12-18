# Tasks

## Phase 1: Implementation

- [x] [serial] Define build and installed-version adapters with bounded resources and the existing Rust adapter. r[regression_bisect.adapters]
- [x] [serial] Freeze and verify inputs, flags, target, reference and exact failure contract before search. r[regression_bisect.predicate]
- [x] [serial] Record all trial classes and return bounds, skipped entries and limits for incomplete searches. r[regression_bisect.interval]

## Phase 2: Verification

- [x] [serial] Check Rust bounds and unavailable tools, a C-family release list and a valid and invalid commit path. r[regression_bisect.adapters]
- [x] [serial] Test valid, reversed, both-good and unrelated-failure endpoints. r[regression_bisect.predicate]
- [x] [serial] Use a known transition, incompatible builds, a flaky midpoint, exhausted limits and a nonmonotonic trace. r[regression_bisect.interval]

Eight C-family controls passed. The Rust bisect arguments and missing-tool control are unit tested. The live Rust search still needs cargo-bisect-rustc and network access.

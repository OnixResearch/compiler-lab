# Tasks

## Phase 1: Implementation

- [x] [serial] Add an explicit candidate setup with pinned inputs, report contracts, and separate state roots to the Mantle adapter. r[mantle_dep.candidate]
- [x] [serial] Run the dependency edit, warm build, clean build, and direct Cargo reference. Capture the executed products and a replay record. r[mantle_dep.edited_product]

## Phase 2: Verification

- [x] [serial] Check exact producer selection, a wrong executable, and a prefetch-only result. Confirm that the baseline pin stays unchanged. r[mantle_dep.candidate]
- [ ] [serial] Run both revisions on the workspace. Substitute the old product for the edited warm product and check the mismatch evidence. r[mantle_dep.edited_product]

Seven controls passed. The native comparison needs the pinned Linux tools and a selected candidate revision with its report contract.

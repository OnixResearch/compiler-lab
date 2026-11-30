# Tasks

## Phase 1: Implementation

- [x] [serial] Add the opt-in compile and link matrix, source and tool identity checks, separate directories, and ordered object records. r[yarpgen_link.bound_builds]
- [x] [serial] Check executed results against the saved corpus and add source-only replay with distinct compile, link, and execution outcomes. r[yarpgen_link.checked_outputs]

## Phase 2: Verification

- [x] [serial] Exercise the pinned toolchain, swapped objects, and a missing ThinLTO linker. Confirm that neither mode can reuse the other executable. r[yarpgen_link.bound_builds]
- [x] [serial] Replay all eight sources in both modes. Apply the wrong-output control separately to each executable. r[yarpgen_link.checked_outputs]

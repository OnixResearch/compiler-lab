# Tasks

## Phase 1: Implementation

- [x] [serial] Bound each lane to ten seconds and 64 KiB of captured output. Clean temporary files on all exits. r[doctor.probe]
- [x] [serial] Distinguish disabled profiles, missing tools, failed version queries, failed execution, and timeout. Never install software. r[doctor.report]

## Phase 2: Verification

- [x] [serial] Test passive mode with a sentinel executable. Test timeout, wrong output, and nonzero compiler exit. r[doctor.probe]
- [x] [serial] Compare both formats on identical fixtures. Verify missing versions stay unknown and active failures return nonzero. r[doctor.report]

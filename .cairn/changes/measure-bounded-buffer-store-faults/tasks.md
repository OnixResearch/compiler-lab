# Tasks

## Phase 1: Implementation

- [x] [serial] Add bounded-buffer measurement with identical row initialization and one omitted memory effect per site. Compare all output words. r[buffer_faults.full_observation]
- [x] [serial] Report detected, overwritten, and other undetected sites with counts separate from scalar fault rates. r[buffer_faults.outcomes]

## Phase 2: Verification

- [x] [serial] Check a buffer-only difference, the no-store case, and preservation of the observation update. r[buffer_faults.full_observation]
- [x] [serial] Check seed 2 and the final zero-write control. Repeat the frozen 32-seed probe and reconcile all 65 sites. r[buffer_faults.outcomes]

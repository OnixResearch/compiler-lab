# Tasks

## Phase 1: Implementation

- [x] [serial] Specify the admitted operations and derive signatures, regions, access indices, and observation order from terms. r[rewrite_effects.derived_signature]
- [x] [serial] Check typed substitutions and dependencies before union or extraction. Bind the effect decision to the value-check receipt. r[rewrite_effects.derived_signature] r[rewrite_effects.preserve_observations]

## Phase 2: Verification

- [x] [serial] Admit the checked pure cancellation. Reject changed types and unknown effects even if the candidate declares itself pure. r[rewrite_effects.derived_signature]
- [x] [serial] Reject a missing or reordered store and a removed checksum update. Check all observable words on replay. r[rewrite_effects.preserve_observations]

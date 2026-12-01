# Tasks

## Phase 1: Implementation

- [x] [serial] Add the separate manifest and interface with bound layout facts and both call directions. r[abi_float.records]
- [x] [serial] Check all field comparisons with the complete-result policy. Add a same-signature wrong-field control. r[abi_float.field_checks]

## Phase 2: Verification

- [x] [serial] Run both functions and both directions on the pinned target. Check that a target mismatch stays unsupported. r[abi_float.records]
- [x] [serial] Detect the swapped return fields and a missing result. Check that a compile failure cannot satisfy the value control. r[abi_float.field_checks]

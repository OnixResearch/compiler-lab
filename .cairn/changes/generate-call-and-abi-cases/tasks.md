# Tasks

## Phase 1: Implementation

- [x] [serial] Implement the case reader, seeded generator, limits, and interpreter. r[callgen.graph]
- [x] [serial] Generate matching KDL, C, and Rust declarations and objects. Check layouts, linked calls, and function results. r[callgen.boundary]
- [x] [serial] Add the pressure body, linked-code evidence check, and preserving assembly probe. r[callgen.preservation]
- [x] [serial] Add per-input comparison, control builds, evidence retention, and replay admission. r[callgen.observation]

## Phase 2: Verification

- [x] [serial] Check deterministic chain and diamond cases and reject invalid edges and budgets. r[callgen.graph]
- [x] [serial] Exercise the fixed arity and record corpus. Remove one edge witness and one result separately. r[callgen.boundary]
- [x] [serial] Compare a conforming control with the isolated x19 control. Refuse a spill-only pressure witness. r[callgen.preservation]
- [x] [serial] Run both controls and clean siblings. Check field differences, missing execution, and changed object identity. r[callgen.observation]

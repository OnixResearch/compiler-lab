# Tasks

## Phase 1: Implementation

- [x] [serial] Define versioned canonical forms, compare full descriptors and preserve member references. r[reduced_groups.shape]
- [x] [serial] Bind each optimization mode to the reduced witness, target, effective configuration, and observed predicate. r[reduced_groups.modes]
- [x] [serial] Validate pass evidence references and expose a separate optional subgroup dimension. r[reduced_groups.pass]
- [x] [serial] Publish deterministic group descriptors and member counts separately from original signatures. r[reduced_groups.advisory]

## Phase 2: Verification

- [x] [serial] Test local renames, a changed edge, an unreproduced reduction and colliding lookup digests. r[reduced_groups.shape]
- [x] [serial] Vary only the speed outcome, remove its trial and change the target in independent controls. r[reduced_groups.modes]
- [x] [serial] Test matching receipts, a different pass, an unrelated receipt and no pass evidence. r[reduced_groups.pass]
- [x] [serial] Compare source report digests before and after indexing and check the multi-observation counts. r[reduced_groups.advisory]

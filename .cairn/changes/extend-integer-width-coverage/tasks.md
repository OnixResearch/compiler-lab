# Tasks

## Phase 1: Implementation

- [x] [serial] Add the six boundary cells and width-specific shift-count cells. r[integer_width.narrow_matrix]
- [x] [serial] Add a bounded wide schema, a limb oracle, and a Rust emitter with exact result decoding. r[integer_width.wide_words]
- [x] [serial] Dispatch by version and bind replay, reducer predicates, and capability reports to the width. r[integer_width.version]

## Phase 2: Verification

- [x] [serial] Run the interpreter and supported emitters against fixed answers. Check the wrong-extension control. r[integer_width.narrow_matrix]
- [x] [serial] Check independent carry, borrow, shift, save, and high-limb vectors. Inject each truncation separately. r[integer_width.wide_words]
- [x] [serial] Compare old seed fixtures byte for byte. Replay a reduced high-limb control and refuse an unsupported lane. r[integer_width.version]

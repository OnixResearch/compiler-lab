# Tasks

## Phase 1: Implementation

- [x] [serial] Read and validate a named symbol extent. Record separate file, section, and function measurements with artifact and relocation identities. r[function_bytes.bound_extent]
- [x] [serial] Add same-entry comparison for both fixtures and keep it separate from the arm64 execution evidence. r[function_bytes.comparison]

## Phase 2: Verification

- [x] [serial] Check a valid symbol, an absent symbol, a zero size, and an out-of-section extent. r[function_bytes.bound_extent]
- [x] [serial] Repeat the saved fixture comparisons. Check non-code growth and a same-size byte change separately. r[function_bytes.comparison]

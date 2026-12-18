# Tasks

## Phase 1: Implementation

- [x] [serial] Define the rank-two graph and side conditions over the bounded integer matrix contract. r[tensor_rewrites.guards]
- [x] [serial] Extract an identity or rewritten plan. Check index maps, complete dot products, physical writes, and costs independently. r[tensor_rewrites.checked_plan]

## Phase 2: Verification

- [x] [serial] Check rectangular, boundary, and padded shapes. Refuse invalid shapes, types, aliases, and exhausted limits. r[tensor_rewrites.guards]
- [x] [serial] Check a valid transposed product and controls with a wrong map or padding write. Retain the identity comparison. r[tensor_rewrites.checked_plan]

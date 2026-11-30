# Tasks

## Phase 1: Implementation

- [x] [serial] Specify the canonical identities and implement local publication and verified lookup for LLVM pair inputs. r[proof_reuse.bound_relation]
- [x] [serial] Retain the original receipt as historical evidence. Route fresh acceptance through the existing checker. r[proof_reuse.fresh_verdict]

## Phase 2: Verification

- [x] [serial] Exercise alias reuse, reversed refinement, changed semantics, changed tools, and corrupt or partial records. r[proof_reuse.bound_relation]
- [x] [serial] Remove the checker after a valid run. Confirm that a cache hit cannot satisfy a fresh gate. r[proof_reuse.fresh_verdict]

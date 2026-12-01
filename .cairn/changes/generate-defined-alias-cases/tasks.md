# Tasks

## Phase 1: Implementation

- [x] [serial] Implement the versioned case, generator, endpoint checks, and interval classifier. r[aliasgen.geometry]
- [x] [serial] Implement the shared byte-operation contract and separate C and Rust kernels and drivers. r[aliasgen.access]
- [x] [serial] Implement the byte interpreter, per-input reset, complete result format, and strict comparison. r[aliasgen.oracle]
- [x] [serial] Add isolated control builds and replay with case, artifact, and tool identities. r[aliasgen.controls]

## Phase 2: Verification

- [x] [serial] Replay fixed geometry classes in both orders. Check exact endpoints, one-byte excess, and overflow. r[aliasgen.geometry]
- [x] [serial] Inspect fixed emitter fixtures for raw byte access, shift widths, sequencing, and pointer origin. Reject unsupported operations. r[aliasgen.access]
- [x] [serial] Check the hand-computed example across repeated inputs. Reject omitted, extra, and duplicate observations. r[aliasgen.oracle]
- [x] [serial] Check each wrong observation separately and restore each clean sibling. Refuse a stale artifact hash. r[aliasgen.controls]

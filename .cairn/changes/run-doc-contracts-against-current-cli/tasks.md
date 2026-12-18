# Tasks

## Phase 1: Implementation

- [x] [serial] Move CLI subprocess checks into an integration target. Remove their hard-coded executable fallback. r[ci.docs_current_cli]
- [x] [serial] Run the integration target and the remaining documented unit checks in the docs workflow. r[ci.docs_current_cli]

## Phase 2: Verification

- [x] [serial] Run the docs commands on a clean checkout with an empty target directory. r[ci.docs_current_cli]
- [x] [serial] Confirm that a stale default binary cannot affect the result with a separate target directory. r[ci.docs_current_cli]

The first clean run exposed two tests that replaced the project shell's OCaml paths with absent local links.
The Rocq and F* checks now use the shell's pinned compiler and libraries. Each lane passed all four backend checks.

The documentation check passed for all 16 documents. With an empty external Cargo target directory, 10 unit tests and 28 subprocess tests passed.
The same tests passed with an executable at `target/debug/compiler-lab` that would exit 97 and record a call. It recorded no call.

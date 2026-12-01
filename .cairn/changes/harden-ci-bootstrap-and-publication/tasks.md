# Tasks

## Phase 1: Implementation

- [x] [serial] Inventory every workflow and composite action. Apply the same rule to new workflows. r[ci.actions]
- [x] [serial] Authenticate the digest against independently verified upstream provenance. Record the source and reviewer with the pin. r[ci.bootstrap]
- [x] [serial] Transfer sanitized evidence through run-scoped private artifacts. Exclude source, credential files, raw environment, and unreviewed logs. r[ci.release]
- [x] [serial] Move campaign issue creation into job-scoped writers. Disable credential persistence and restrict token environments. r[ci.issues]

## Phase 2: Verification

- [x] [serial] Check a full reviewed pin and reject a short SHA and v4 tag. r[ci.actions]
- [x] [serial] Test the known file and a one-byte mutation with a sentinel execution step. r[ci.bootstrap]
- [x] [serial] Test wrong-run manifests and private source or token canaries. Reject them before transfer. r[ci.release]
- [x] [serial] Check effective job permissions and reject a checkout or build step in either writer. r[ci.issues]

The local policy and boundary controls passed. No hosted bootstrap or publisher ran.

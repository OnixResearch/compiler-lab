# Tasks

## Phase 1: Implementation

- [x] [serial] Schedule daily scans and run the same locked gate on pull requests. Verify a fresh remote sync even when the database commit stays unchanged. r[deps.audit]
- [x] [serial] Store exceptions in a reviewed policy file. Reject wildcards and silent renewal. r[deps.exceptions]
- [ ] [serial] Configure both update ecosystems. Keep reviewer approval and mandatory checks on the protected branch. r[deps.updates]

## Phase 2: Verification

- [x] [serial] Test stale refresh evidence, network failure, lock drift, and an affected transitive crate. r[deps.audit]
- [x] [serial] Test expiry at the exact UTC boundary and verify unrelated advisories still fail. r[deps.exceptions]
- [ ] [serial] Inspect sample Cargo and Actions update diffs. Reject stale lockfiles, mutable pins, and unattended merges. r[deps.updates]

Twelve local controls passed. Branch protection, bot review settings, and the hosted audit still need live checks.

# Tasks

## Phase 1: Implementation

- [x] [serial] Add two explicit compiler jobs independent of directory overrides. r[deliveries.toolchain]
- [ ] [serial] Inventory dynamic libraries and external tools per archive. Publish target-specific installation instructions and checksum manifests. r[deliveries.native]
- [ ] [serial] Pin the base by digest and compiler packages by version and checksum. Record final image digest and supported commands. r[deliveries.image]

## Phase 2: Verification

- [ ] [serial] Check both receipts and reject lock drift. r[deliveries.toolchain]
- [ ] [serial] Test downloaded bytes on both platform floors without build caches. r[deliveries.native]
- [ ] [serial] Check version output and compile or execute each advertised lane without host mounts. r[deliveries.image]

Four local controls checked archive and image identity refusals. Both OCI base pins passed the local pin check. No hosted archive, image, or publication job ran.

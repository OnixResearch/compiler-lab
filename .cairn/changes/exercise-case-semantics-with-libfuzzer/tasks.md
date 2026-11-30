# Tasks

## Phase 1: Implementation

- [x] [serial] Add the isolated fuzz package, bounded entry point, independent oracle, and seed corpus. r[case_fuzz.target]
- [x] [serial] Prepare the upstream project configuration, build recipe, contacts, and corpus manifest for submission. r[case_fuzz.service]

## Phase 2: Verification

- [x] [serial] Run a fixed corpus and a wrong-result control and replay the saved input. r[case_fuzz.target]
- [x] [serial] Verify the local image and record service enrollment separately from the local check. r[case_fuzz.service]

The amd64 Ubuntu 24.04 container built the target with AddressSanitizer and ran 1000 bounded runs on the fixed corpus. The wrong-result control saved the seed input. Replay reported row 0, column 0, with actual 131073 and reference 131072. No OSS-Fuzz service record exists.

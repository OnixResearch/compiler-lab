# Tasks

## Phase 1: Implementation

- [x] [serial] Add the isolated fuzz package, bounded entry point, independent oracle, and seed corpus. r[case_fuzz.target]
- [x] [serial] Prepare the upstream project configuration, build recipe, contacts, and corpus manifest for submission. r[case_fuzz.service]

## Phase 2: Verification

- [x] [serial] Run a fixed corpus and a wrong-result control and replay the saved input. r[case_fuzz.target]
- [ ] [serial] Verify the local image and record service enrollment separately from the local check. r[case_fuzz.service]

A direct libFuzzer build completed 1000 bounded runs without coverage instrumentation. It saved the deliberate wrong-result input. Replay reported row 0, column 0, with actual 131073 and reference 131072. No OSS-Fuzz image check or service run took place.

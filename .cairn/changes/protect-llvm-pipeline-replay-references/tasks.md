# Tasks

## Phase 1: Implementation

- [x] [serial] Check output aliases and cleanup paths before side effects. Load the reference once and refuse collisions with a useful output-path message. r[pipeline_replay.reference]
- [x] [serial] Compare the fresh results with the saved reference and report a field-level mismatch for omitted held-out work. r[pipeline_replay.comparison]

## Phase 2: Verification

- [x] [serial] Check the default collision, path aliases, and a reference under the work directory. Verify the original digest after each refusal. r[pipeline_replay.reference]
- [x] [serial] Replay the addition and multiplication fixtures with distinct output. Check matching and missing held-out work and preserve the reference in both cases. r[pipeline_replay.comparison]

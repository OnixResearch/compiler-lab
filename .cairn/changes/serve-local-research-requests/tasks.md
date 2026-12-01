# Tasks

## Phase 1: Implementation

- [x] [serial] Add the local method schema, core dispatch, evidence handles, and Python client. r[research_rpc.methods]
- [x] [serial] Add request limits, ownership checks, cancellation, and structured disconnect handling. r[research_rpc.session]

## Phase 2: Verification

- [x] [serial] Compare equivalent CLI and client requests, including a maximum word and an unavailable lane. r[research_rpc.methods]
- [x] [serial] Check cancellation, peer isolation, and rejection of an unowned evidence handle. r[research_rpc.session]

Seven live tests passed on arm64 macOS. They check CLI parity, exact words, absent tools, deadlines, peer ownership, and disconnect cleanup.

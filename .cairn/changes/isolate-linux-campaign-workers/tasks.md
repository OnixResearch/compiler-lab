# Tasks

## Phase 1: Implementation

- [x] [serial] Route all selected stage types through isolated workers or explicit refusal. r[linux_workers.coverage]
- [x] [serial] Record policy identities in versioned campaign and replay evidence. r[linux_workers.replay]

## Phase 2: Verification

- [ ] [serial] Check native and JIT workers, an absent sandbox, a denied read, and descendant cleanup. r[linux_workers.coverage]
- [ ] [serial] Compare trusted and isolated results and replay the isolated bundle without its boundary. r[linux_workers.replay]

## Evidence

The worker path uses the host policy from `isolate-linux-native-candidates`.
The validation section records the exact host commands and the refusal rows.
No eligible Linux host ran the native or JIT worker controls.
An absent sandbox, a denied read, descendant cleanup, and replay without the policy remain unverified.
Three worker unit tests passed on arm64 macOS. No isolated campaign result exists.

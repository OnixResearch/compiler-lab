# Tasks

## Phase 1: Implementation

- [x] [serial] Add the opt-in shared-class launch matrix, strict model comparison, and retained per-process identities and logs. r[hotspot_method.shared_class]
- [x] [serial] Parse exact target installations and bind later runtime events by compile ID. Report missing evidence apart from semantic errors. r[hotspot_method.installation]

## Phase 2: Verification

- [x] [serial] Compare all launches on the frozen case. Check a changed class digest, a wrong output word, and diagnostic text in the result stream. r[hotspot_method.shared_class]
- [x] [serial] Check the forced installation and interpreter control. Reject queued-only, other-method, and missing logs as positive evidence. r[hotspot_method.installation]

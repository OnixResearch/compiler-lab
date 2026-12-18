# Tasks

## Phase 1: Implementation

- [x] [serial] Define versioned tables, provenance keys, conflict checks and a rebuild path. r[campaign_history.ingest]
- [x] [serial] Import partial checkpoints explicitly and reconcile their run keys and prefixes with final reports. r[campaign_history.partial]
- [x] [serial] Expose parameterized read-only queries with explicit filters, counts and denominators. r[campaign_history.rates]
- [x] [serial] Import bound coverage and timing evidence with comparability keys and explicit absence reasons. r[campaign_history.measurements]

## Phase 2: Verification

- [x] [serial] Compare source digests and row counts after repeat, conflict, unsupported schema and rebuild controls. r[campaign_history.ingest]
- [x] [serial] Test an uncommitted tail, a short journal, a conflicting prefix and a matching final report. r[campaign_history.partial]
- [x] [serial] Check the mixed run, empty range, partial exclusion and two identities with the same version label. r[campaign_history.rates]
- [x] [serial] Query matched and changed maps, mismatched time scopes, missing identity, NULL duration and measured zero. r[campaign_history.measurements]

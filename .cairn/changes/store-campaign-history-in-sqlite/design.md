# Store campaign history in a derived SQLite database

## Decisions

Use a versioned database schema and ingestion contract. Record input schema, source digest, run identity, completion state and provenance for each measurement. Use one transaction per run. Treat a repeated final report digest as the same evidence. An explicit stable run key ties a committed checkpoint to its final report. Reject conflicts rather than guessing from paths or seeds.

Index cases once per run and observations by case and ordinal. Keep signed and unsigned witness values lossless if indexed. Store only fields needed for queries, not raw source or private logs. Preserve absent measurements as NULL with a reason.

Partition by measured tool version and executable or build identity, lane, target and workload. Never infer a compiler from its filename. Record coverage metric, unit, scope, instrumentation and source-map identity. Record duration unit, timing scope, host and profile. Do not use ingestion time for run dates or run duration.

## Rejected Alternatives

Do not combine incompatible measurements into a trend. Do not count multiple failed observations as multiple failed cases.

## Verification

Use fixed JSON fixtures with hand-counted totals. Compare queries before and after repeated import, partial completion and a clean rebuild.

## Risks and Limits

Old reports can lack compiler identity, run time or a trusted date. Return unknown and keep the source reference. The database inherits local evidence access restrictions.

# Count failures across all selected backends

## Why

A one-case C matrix recorded `unavailable` for the first driver and `compiler_failure` for a later driver. The summary printed `0 fail, 1 unverified`. The second driver was a deliberate failure control, not an upstream compiler defect.

## What Changes

Classify a case from all its observations. Reserve the unverified count for cases with no failure and no complete pass.

## Impact

`src/lab.rs` owns the counters and summary. The change affects `campaign.json`, the console verdict, and consumers that triage failed cases.

## Out of Scope

Preserve the raw backend outcomes, failure signatures, exit evidence, and bundle paths. Do not reclassify a process failure as a proven compiler defect.

# Store each campaign case once before final publication

## Why

After each case, `src/lab.rs` serializes all results and replaces `campaign.json`. For 200 completed cases, those snapshots contain 20,100 case entries. The writer also truncates the current file before the replacement is complete.

## What Changes

Record each case once as it completes. Publish a small progress record. Assemble the existing full report once at completion.

## Impact

Long campaigns avoid repeated serialization of past cases. Consumers can distinguish interrupted evidence from a complete report. Keep the final schema, case order, signatures, and failure bundle paths.

## Out of Scope

Do not change generation, compiler execution, or failure predicates. Do not claim a throughput gain from serialization counts alone.

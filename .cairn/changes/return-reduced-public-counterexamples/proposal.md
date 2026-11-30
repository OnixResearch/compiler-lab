# Return reduced public counterexamples before final selection

## Why

The [feedback path](../../../src/native_candidate/comparison.rs) checks public inputs under fixed budgets. Its comparison report is evaluator evidence, not a safe prompt attachment. Final snapshots contain private inputs and reference results.

## What Changes

Add a local adapter for `native-candidate --comparison DIR --feedback`. Return a bounded public witness for a reproducible output mismatch. Keep the complete evidence, attempt history, and final score inside the evaluator.

## Impact

Reuse [the public and private partitions](../../../src/dataset/partition.rs), the comparison ledger, and [the return and output checks](../../../src/native_candidate.rs). Preserve the ordinary command, attempt charges, and final replay semantics.

## Out of Scope

No automatic provider request, credentials, private-data transfer, model invocation, new campaign, candidate repair by the evaluator, or feedback after private scoring.

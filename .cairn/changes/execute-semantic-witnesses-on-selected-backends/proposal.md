# Test new semantic witnesses on the selected backends

## Why

A local probe used `scalar-v2` seeds 1 through 32, size 24, and a search budget of 512. In three cases, a saved input reached a target that [witness search](../../../src/semantic_trace.rs) marked unresolved. Search also reached 24 case-specific targets that the saved rows missed. The [campaign](../../../src/lab.rs) records its search summary after backend execution.

## What Changes

Add an opt-in profile that traces the saved rows first. Use a separate execution batch to test witnesses for new targets on the selected backends. Keep the original case and its input order.

## Impact

A report distinguishes targets reached by saved inputs, targets reached only by model search, and witness rows actually tested on each backend. Existing `semantic-trace-v1` records keep their meaning.

## Out of Scope

No solver, claim of unreachability, backend path instrumentation, or change to default campaigns. Do not use private scoring inputs as feedback.

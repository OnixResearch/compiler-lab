# Check two protocol branches through Lattice

## Decisions

Pin the producer revisions and schemas that the selected Lattice revision accepts. Keep the admitted global protocol, every local protocol, the role map, driver identity, and limits. A missing artifact stops its dependent stage. Do not change the historical blocked receipt.

Freeze the global expectations before projection. Role A selects `left` or `right`, and both B and C learn the choice. B initially owns `x`, and C owns `y`. On `left`, B transfers `x` to C. On `right`, C transfers `y` to B. Bind message IDs, labels, directions, payload references, ownership transitions, and terminal states.

First compare the finite global and local models. Then use a validation driver linked to the pinned Lattice library. Exercise its real intake and session transitions with a deterministic local adapter. Check each received envelope. Treat independent events as unordered only where the frozen contract specifies no order. Compare a completed trace with the expected obligations for that branch.

Keep bundle admission, finite correspondence, and observed execution as separate results. Record the first unmatched obligation and the trace prefix. A timeout or incomplete capture is not a semantic counterexample.

## Rejected Alternatives

The public CLI without a working adapter cannot supply this consumer trace. An adapter that accepts every envelope would miss a dropped transfer. A second production projector would not test the actual Lattice consumer.

## Verification

Complete each branch under the same limits. Check a wrong branch label and a completed trace with an omitted receive. Use valid artifact identities for the semantic control. Separately try an incompatible bundle to test intake refusal.

## Risks and Limits

A missing producer artifact, incompatible cohort, or absent runtime can prevent execution. Evidence for a finite model does not show that Lattice dispatched any event.

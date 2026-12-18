# Check optimized debugger locations before local values

## Decisions

Compile the unchanged fixture with the same pinned compiler, target, and full debug information. Select O2 only for the new cell. Bind the source, binary, debug companion, driver, and debugger identities to that cell.

Record each requested file and line, all resolved locations, breakpoint IDs, hit order, and source frames. Include inline call-site ancestry where the debugger supplies it. Resolution alone is not a live stop. Do not treat two locations at the same library line as two confirmed fixture observations.

At each live stop, match the expected marker to a unique source frame. A direct match or an unambiguous inline call site must identify that marker in the fixture. Check values only in their bound frames. A nearest line, function name alone, or the wrong frame cannot supply a match.

Use the [existing type and value contract](../../../src/validation/debugger.rs#L915-L934). Keep missing or ambiguous source attribution, unavailable locals, wrong readable values, and denied launch as distinct details. The optimized cell passes only with both ordered stops and every expected value.

## Rejected Alternatives

A breakpoint that resolves to an address does not show that the process stopped at the requested source point. Reading a same-named variable from another inline frame would test a different value.

## Verification

On a host with launch permission, check `scalar` and `pair.left` at both markers along with the unchanged locals. Repeat against the same binary with only the second expected scalar changed to the first value. The control must fail at that comparison, not at source resolution.

## Risks and Limits

A legal optimization can move a source point or remove a local. Report lost observability separately from an incorrect value. Never infer a compiler defect from a missing debugger capability.

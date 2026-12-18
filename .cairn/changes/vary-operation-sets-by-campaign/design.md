# Vary operation sets by campaign

## Decisions

Define a versioned mask over stable `Op` names, not enum ordinals. Accept an explicit ordered-independent name set or draw a nonempty set once from a separate campaign mask seed. Sort names, reject duplicates and unknowns, then retain the canonical list, policy version, digest, and mask seed if used. Trial seeds still use the campaign seed plus trial index.

The mask restricts operations in the case language, not helper instructions in compiled code. Intersect each operation table with the mask before sampling. Cover both [branch arms and every switch arm and default](../../../src/evaluator.rs#L89-L147), as well as scalar, loop, and narrow steps. Disable ineligible shapes, including fixed switches outside the mask. A singleton mask cannot supply distinct branch arms. Select a legal scalar step instead of retrying indefinitely.

Attach policy and digest to the campaign journal, trial identity, corpus parent, failure bundle, and reduction record. Keep the canonical list available for standalone replay. The identity joins case bytes, generator version, seed, size, and mask. Two masks can produce identical bytes without becoming the same trial. Do not reconstruct the mask from used operations.

Validate closure before every evaluation, including mutation and reducer candidates. Reject a parent or replay decision from a different mask. A reduced case can use fewer operations, but its allowed set and original failure predicate stay fixed. Keep legacy, unmasked replay separate from the new policy.

Pair a full mask with sampled subsets under the same sampler. Use the same instrumented binary, machines, size, case seed sequence, backend options, cache policy, and resource limits. Predeclare paired seeds and equal per-arm elapsed-time budgets. Alternate arm order. Count only complete trials before the cutoff, but charge all setup and failed attempts by the same rule.

## Rejected Alternatives

Zero sampling weights alone cannot prevent an excluded operation in a fixed switch, imported parent, or reducer rewrite. A seed alone cannot identify a trial after the mask changes.

## Verification

Use singleton `xor` and two-operation `{add,xor}` fixtures. Inject `mul` in the unused branch or switch default. Reject it before execution. Replay exact bytes with no random draw. Refuse a changed mask even when it admits the same bytes.

For the [compiler-region metric](../../../docs/coverage.md#export-a-fixed-campaign), report per-pair distinct covered regions, executed trials, elapsed time, timeouts, and distinct replayed failure signatures. Keep raw arm results and differences, including zero or negative differences. Separate measured compiler regions from generated operation counts.

## Risks and Limits

Timing noise and rare failures limit the experiment. An unmatched tool identity or cost budget invalidates the pair. A different operation histogram alone does not show a discovery gain.

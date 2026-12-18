# Guard local rewrites with types and observable effects

## Decisions

Derive types, data dependencies, bounded reads, writes, and ordered observations from the original and candidate terms. Identify the region and index of each memory access. Treat schema 2 checksum updates as observations. An absent effect description is not an empty effect set.

Substitute a pure subterm of the same type only after the value check also passes. Do not delete or duplicate a visible store or checksum update. Refuse reordering when independence or non-aliasing is unknown. Preserve the observable order and arguments of retained effects.

## Rejected Alternatives

An unordered permission set would accept two writes to one cell in the wrong order. Comparing only the final accumulator would miss both an output buffer change and a checksum change.

## Verification

Use a schema 1 double-XOR cancellation with no intervening effect. Try the same step deletion under schema 2. Try two stores to one output cell in reverse order. Compare all return words and output words with the evaluator.

## Risks and Limits

The check is deliberately conservative. Refusing a valid but unclassified rewrite is not evidence of a compiler defect. Matching effects alone is not a value proof.

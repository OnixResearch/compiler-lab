# Reuse local proof inputs without reusing a verdict

## Decisions

Hash the exact artifact bytes with a type tag and encoding version. For structured inputs, define one canonical encoding and include referenced dependency hashes. Keep an alias outside the immutable record. Never use an egglog class number as a content identity.

Key a relation record by ordered subject hashes, observation profile, input domain, direction, target layout, poison policy, emitter identity, and checker identity with options. Verify these bindings and the bytes on lookup. Publish complete entries atomically. On a miss or damaged entry, rebuild inputs or report failure.

## Rejected Alternatives

A source-only key loses the target and the relation direction. A common hash format does not make two programs equivalent.

## Verification

Rename an alias without changing its content. Reverse a refinement pair. Change only the schema 1 final-result contract to the schema 2 checksum contract. Corrupt a stored module. Check each lookup and the fresh-check receipt.

## Risks and Limits

Reuse can reduce input preparation, not the cost of a mandatory fresh check. Label retained evidence separately. Do not claim a cache speed increase without a measurement.

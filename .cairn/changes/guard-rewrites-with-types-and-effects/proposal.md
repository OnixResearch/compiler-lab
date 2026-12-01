# Guard local rewrites with types and observable effects

## Why

[Kitten](https://kittenlang.org/) makes stack signatures and permissions explicit. The lab already distinguishes input reads, output stores, and per-step checksum observations. A scalar equality alone cannot justify dropping or duplicating one of those operations.

## What Changes

Derive a typed input and output signature and an effect summary for a rewrite region. Check both against the observation contract before a rule can change the region.

## Impact

Start with pure scalar terms, bounded buffer operations, and schema 2 observations from `src/case.rs` and `src/evaluator.rs`. Reject an unsupported operation rather than treating it as pure.

## Out of Scope

Do not add a Kitten compiler lane, a general effect system, or a new execution sandbox. Keep the existing evaluator as the semantics reference.

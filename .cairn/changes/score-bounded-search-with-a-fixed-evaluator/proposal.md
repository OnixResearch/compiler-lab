# Score bounded candidate search with a fixed evaluator

## Why

[FunSearch](https://deepmind.google/blog/funsearch-making-new-discoveries-in-mathematical-sciences-using-large-language-models) separates a candidate proposer from its evaluator. The lab already separates public feedback from private scored inputs in its native-candidate workflow. Apply that boundary to a search over scalar terms.

## What Changes

Compare a fixed first choice and a bounded iterative proposer on the same tasks. Give the proposer public feedback only. Score the frozen first and final candidates under one unchanged private evaluator.

## Impact

Reuse the budget and final-submission rules in `docs/workflows.md`. Submit data in a typed term grammar. Use a deterministic enumerator as the baseline so the experiment needs no external model.

## Out of Scope

No agent code changes, online weight updates, or network service. No changes to the native assembly execution boundary. A private sample score is not proof of general equivalence.

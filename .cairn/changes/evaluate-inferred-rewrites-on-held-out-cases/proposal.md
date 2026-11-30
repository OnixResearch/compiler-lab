# Compare inferred scalar rewrites on held-out cases

## Why

The receipt in `validation/egglog_candidates/receipt.json` records two unchanged held-out terms. Both passed the LLVM pair check. [Ruler](https://github.com/uwplse/ruler) offers a way to discover rules rather than add each rule by hand.

## What Changes

Infer rules for pure wrapping 64-bit terms on a training corpus. Freeze the rules before opening a new held-out corpus. Compare the results with identity, greedy, and fixed-rule egglog baselines.

## Impact

Extend the opt-in egglog candidate experiment. Report checked cost reductions, ties, rejected candidates, and resource stops by structural family.

## Out of Scope

Exclude schema 2 step observations and effectful terms. A smaller term does not establish a runtime speed increase. A checked LLVM pair does not establish a general source rule.

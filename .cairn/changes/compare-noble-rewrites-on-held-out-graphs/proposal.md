# Compare Noble rewrite strategies on held-out graphs

## Why

[Noble #107](https://github.com/OnixResearch/noble-lang/issues/107#issuecomment-6969743219) reports a successful check and replay. The certified fold and its baseline compiled to the same nine machine-code bytes. The result does not establish a speed gain.

## What Changes

Add a separate, opt-in Noble graph contract. Compare a frozen inferred rule set with the current greedy strategy on unseen graph families. Check the producer artifacts before comparing the emitted code.

## Impact

Noble owns graph admission, certificate semantics, and its graph-to-LLVM claim. The lab owns the independent pair check, native comparison, and per-graph quality report. Keep the original #107 contract and receipt unchanged.

## Out of Scope

Use two concrete I64 inputs and one I64 result with wrapping arithmetic. Exclude effects, floating point, production backend changes, and rules outside the certificate profile.

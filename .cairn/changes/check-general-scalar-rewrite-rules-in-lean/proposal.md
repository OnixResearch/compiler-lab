# Check general scalar rewrite theorems in Lean

## Why

A checked LLVM pair covers one emitted source and target. A reusable source rule needs a theorem about all substitutions in its declared domain. The existing statement audit and `validation/lean_reuse` separate the statement, proof artifact, and fresh checks.

## What Changes

Freeze a Lean statement for a wrapping word rule and check supplied proof terms against it. Start with double XOR cancellation for all 64-bit words under a final-word observation.

## Impact

Produce a source-rule receipt distinct from the existing module-pair receipt. A [LeanDojo](https://leandojo.readthedocs.io/en/latest/user-guide.html) search or pinned Mathlib tactic can propose a proof. Only the admitted checker path decides acceptance.

## Out of Scope

Do not certify the LLVM emitter, change the compiler, train a prover, or infer a schema 2 checksum law from a final-word theorem.

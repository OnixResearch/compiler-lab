# Keep the reference program fixed during retained Verilog reduction

## Why

`src/reduce.rs` keeps a retained Verilog module unchanged but sends its case through the full program simplifier. `evaluate_retained_verilog` computes the expected words from each candidate case. [INFERENCE] A change to the model can create a disagreement that the original program did not exhibit.

## What Changes

In retained-module mode, minimize only the input rows and their scalar values. Compare every candidate and the final witness with the original reference program.

## Impact

A verified retained witness identifies inputs for the original simulator relation. `src/reduce.rs`, `src/lab.rs`, and `docs/workflows.md` describe or implement this boundary.

## Out of Scope

Keep program transformations for generated candidates, where the module can change with the model. Do not change simulator qualification or claim a global minimum.

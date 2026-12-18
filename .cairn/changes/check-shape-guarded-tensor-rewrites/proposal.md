# Check tensor rewrites under explicit shape and layout rules

## Why

[Tensat](https://github.com/uwplse/tensat) and [Glenside](https://github.com/gussmith23/glenside) search tensor programs with rewrite rules. `extensions/integer_matmul` already checks bounded rectangular matrices, wrapping arithmetic, physical indices, and output padding.

## What Changes

Add a separate opt-in tensor rewrite experiment over the existing wrapping-u32 contract. Compare extraction with identity for rank-two transpose and matrix multiplication. Use independent checks before crediting any result.

## Impact

Use the matrix corpus, reference evaluator, and schedule checks as the evidence boundary. Retain the source graph, extracted graph, shape guards, index maps, and results for each shape.

## Out of Scope

Do not extend the scalar LLVM pair profile. Exclude floating point, broadcasting, aliased output, and device kernels. Do not infer hardware performance from a graph cost.

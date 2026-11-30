# Protect the LLVM pipeline replay reference

## Decisions

Resolve the replay and output paths before the [work directory cleanup](../../../validation/llvm_pipelines/run.py#L98-L103). Account for relative paths and symbolic links. For existing files, compare file identities as well as resolved paths. Refuse a reference inside the work tree that the run removes.

If the output aliases the reference, stop with a nonzero exit and name the need for a distinct `--out`. This applies to the default output too. Do not select a surprise destination. Read and parse an admissible reference once before the run. Keep that value for the comparison.

For separate paths, compare the existing replay fields, including the presence and content of the held-out block. Do not make elapsed times an identity. Report the first differing field. A fresh output may describe a mismatch, but the reference must stay unchanged.

## Rejected Alternatives

Reading the reference before writing the same file could preserve the comparison in memory but still destroy the original evidence. A check of the path strings alone misses aliases.

## Verification

Create a reference with `--held-out`. Omit the flag on replay. With a distinct output, the held-out comparison must fail. With the default output on the reference path, the runner must refuse before work starts. Check the original digest after both runs.

## Risks and Limits

These checks protect ordinary local replay paths. They do not establish file identity against concurrent external changes.

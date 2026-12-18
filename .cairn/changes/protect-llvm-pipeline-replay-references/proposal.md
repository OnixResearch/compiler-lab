# Protect the LLVM pipeline replay reference

## Why

The [pipeline runner](../../../validation/llvm_pipelines/run.py#L386-L411) writes its output before it reads the replay reference. A local replay omitted the saved `mul` case. With a separate output it failed. With the default output it replaced the reference and reported agreement.

## What Changes

Treat the replay reference as read-only. Reject an output that names the same file. Check the reference before work cleanup, compilation, or receipt publication.

## Impact

A replay cannot approve itself or remove the user’s saved observations. A run with a distinct output still compares the fresh results with the original receipt.

## Out of Scope

Do not change pass pipelines, tool versions, timing thresholds, or the meaning of the held-out case. This change concerns the Python pipeline runner.

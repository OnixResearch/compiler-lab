# Compare retained C++ programs with and without ThinLTO

## Why

The [YARPGen receipt](../../../validation/yarpgen/receipt.json) records eight multi-file programs at `-O0` and `-O2`. A local arm64 macOS probe compiled both translation units separately with pinned Clang 21.1.8. All eight checksums matched the receipt in ordinary and [ThinLTO](https://clang.llvm.org/docs/ThinLTO.html) builds. The probe did not extend the retained corpus report.

## What Changes

Extend the [corpus runner](../../../validation/yarpgen/run.py) with an opt-in link comparison. Retain each compile command, both object identities, the link command, and the executed checksum for each mode.

## Impact

The existing eight programs can check cross-module optimization without a new generator. Report compile, link, and execution failures apart from checksum differences. Keep the original receipt unchanged.

## Out of Scope

Use the pinned arm64 macOS profile. No speed comparison, whole-program correctness claim, new source generation, or change to the default optimizer matrix.

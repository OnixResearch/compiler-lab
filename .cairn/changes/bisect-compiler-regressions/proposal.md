# Bisect compiler regressions across versions or commits

## Why

The [current Rust adapter](../../../src/validation/regression.rs#L1248-L1293) runs `cargo-bisect-rustc` for a reproduced standalone predicate. The [version comparison workflow](../../../docs/workflows.md#compare-compiler-versions) compares two builds without evidence for the intervening revisions.

## What Changes

Add a bounded, opt-in search over an ordered compiler version list or a declared commit ancestry path. Support multiple compiler families through explicit build or executable adapters.

## Impact

Reuse the frozen predicate and standalone witness from [verified packets](../export-verified-upstream-reports/proposal.md) or equivalent local evidence. A search does not need a public packet.

## Out of Scope

No default tool installation, arbitrary repository scripts, automatic issue filing or cause attribution from a version boundary.

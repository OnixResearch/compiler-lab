# Exercise Case semantics with libFuzzer and OSS-Fuzz

## Why

The [case model](../../../src/case.rs) has bounded inputs and replayable semantics. Separate Wasm fuzz receipts do not supply a cargo-fuzz target for the lab itself.

## What Changes

Add a deterministic `cargo fuzz` target for the owned Case decoder, validator, and evaluator. Supply build and smoke artifacts suitable for an OSS-Fuzz project submission.

## Impact

Continuous input generation can check the lab model and its rejection paths without a compiler farm. A retained semantic disagreement must reproduce from its original input bytes.

## Out of Scope

No external compilers, network access, hidden inputs, or arbitrary native code in this target. A local build does not establish OSS-Fuzz enrollment.

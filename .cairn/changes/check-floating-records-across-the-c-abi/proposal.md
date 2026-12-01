# Check floating-point records across the C ABI

## Why

The [ABI Cafe profile](../../../validation/abi_cafe/profile.json) uses integer arguments and records. The [Arm calling convention](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst#homogeneous-floating-point-aggregates-hfa) limits a homogeneous floating-point aggregate to four members. A local arm64 macOS probe passed four-field and five-field records between C and Rust in both directions.

## What Changes

Add a separate opt-in ABI Cafe profile for one record on each side of the four-member boundary. Test each as an argument and return value with matching C and Rust declarations.

## Impact

The lab can compare aggregate calls on one target without a floating-point arithmetic oracle. Use the [complete function result check](../check-every-abi-cafe-function-result/proposal.md) before this profile can pass.

## Out of Scope

Only the pinned `aarch64-apple-darwin` C ABI. No variadic calls, mismatched declarations, arithmetic accuracy tests, or inference about physical registers from matching values.

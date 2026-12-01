# Generate cases with real C ABI calls

## Why

The [case language](../../../docs/architecture.md#case-language) has no call instruction. The [C emitter](../../../src/case.rs#L450-L489) defines binary operation helpers in the caller's translation unit. The optimizer can remove those calls. The [ABI Cafe interface](../../../validation/abi_cafe/tests/profile.kdl) tests fixed signatures. It does not compose their results through a generated graph.

## What Changes

Add an opt-in `call-abi-v1` generator and replay lane. Emit a typed, bounded call graph, a signature manifest, separate C and Rust objects, and an independent expected result. Exercise stack arguments, small and large record returns, and live caller values across nested calls.

## Impact

Use the target and both call directions from the [integer profile](../../../validation/abi_cafe/profile.json). Reuse the [complete result check](../../../validation/abi_cafe/results.py) for generated signature tests. Keep graph execution and register preservation as separate checks. Leave the [pilot receipt](../../../validation/abi_cafe/receipt.json) and scalar case identities unchanged.

## Out of Scope

Do not infer an ABI from successful execution. Exclude recursion, variadic calls, foreign unwinds, packed records, and other target conventions. Do not extend native candidate proof claims to linked programs.

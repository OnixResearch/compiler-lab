# Run ordinary comparison workers inside a Linux boundary

## Why

[Ordinary workers](../../../docs/architecture.md#execution-boundaries) execute native code with process deadlines. A deadline does not restrict host file access or the network.

## What Changes

Add an explicit isolated campaign mode. Wrap compilation, interpretation, and execution for each selected backend, including in-process JIT work in a child.

## Impact

A Linux CI campaign can accept an untrusted corpus only when every selected stage satisfies the policy. Trusted local runs retain their current behavior.

## Out of Scope

No claim of isolation for other commands or platforms. Do not change the scalar model or treat a timeout as a compiler failure.

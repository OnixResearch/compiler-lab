# Drive generation and comparison through a local research API

## Why

The [compatibility profile](../../../docs/cli-reference.md#external-compatibility-profile) covers subprocess calls. The [Python consumer](../../../examples/consume.py) does not expose a callable service for research tools.

## What Changes

Add a versioned local JSON-RPC interface and a small Python client. Let an existing service generate, compare, and replay cases without a new CLI process per request.

## Impact

Research tools can keep one session and reuse the existing Case and evidence contracts. The service returns provenance and structured non-success outcomes.

## Out of Scope

No network service, remote shell, arbitrary command execution, or second implementation of the model. Compiler workers still use their normal execution boundaries.

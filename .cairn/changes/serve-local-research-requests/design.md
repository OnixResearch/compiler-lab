# Drive generation and comparison through a local research API

## Decisions

Expose a local, user-owned endpoint with a fixed method list. Dispatch to the same core code as the CLI. Return a request id, schema version, outcome, and evidence handle under the session root.

Use a lossless encoding for 64-bit words across language boundaries. Accept only declared lane and compiler identities. Set per-request resource limits, restrict evidence access, and support cancellation of owned workers.

The Python client connects to a running endpoint. It does not invoke the CLI to handle each call. Document negotiation and error behavior alongside the existing subprocess profile.

## Rejected Alternatives

Parsing console text would discard outcome distinctions. A shell command field would replace the method contract with unrestricted execution.

## Verification

Generate and replay the same seed using the CLI and the local client. Compare model words, compiler identity, and outcomes rather than timestamps. Cancel a long request and retain its partial status.

## Risks and Limits

Local transport alone is not a sandbox. Do not give an untrusted peer direct access to private scoring inputs, compiler selection paths, or host credentials.

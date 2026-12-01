# Drive generation and comparison through a local research API

## ADDED Requirements

### Requirement: Use one versioned core contract
r[research_rpc.methods]

Generation, comparison, and replay MUST use the same core behavior as the CLI. The API MUST preserve each unsigned 64-bit word exactly.

#### Scenario: Maximum input word

- GIVEN the client sends a valid case with an input above the exact JavaScript integer range.
- WHEN the service compares it and returns evidence.
- THEN the client recovers the original word and the CLI comparison outcome.

#### Scenario: Unsupported protocol

- GIVEN a client asks for an unknown method or version.
- WHEN the service reads the request.
- THEN it returns a structured error and starts no worker.

### Requirement: Bound each request and its evidence
r[research_rpc.session]

The service MUST restrict requests to the session boundary and declared compilers. Cancellation MUST stop owned work without returning a pass.

#### Scenario: Cancelled request

- GIVEN a comparison has active workers for one request.
- WHEN the client cancels that request.
- THEN the service stops its workers and returns an incomplete outcome without changing other requests.

#### Scenario: Unowned evidence

- GIVEN a request names an evidence path outside its session.
- WHEN the service checks the handle.
- THEN it rejects the request without accessing that path.

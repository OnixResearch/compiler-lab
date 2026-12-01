# Run ordinary comparison workers inside a Linux boundary

## ADDED Requirements

### Requirement: Cover every selected stage
r[linux_workers.coverage]

An isolated campaign MUST keep compilation and generated execution outside the trusted parent. It MUST NOT use an unwrapped stage when isolation fails.

#### Scenario: Missing stage policy

- GIVEN a selected backend has no admitted isolated compilation or execution path.
- WHEN the scheduler evaluates that lane.
- THEN it reports unavailable without starting an unwrapped command.

#### Scenario: Isolated comparison

- GIVEN the host admits both compilation and execution for a C case.
- WHEN both optimization levels run in isolated work directories.
- THEN the parent compares their results with the same frozen model.

### Requirement: Preserve the execution boundary in replay
r[linux_workers.replay]

Reports MUST identify the effective policy for each executed stage. Replay of an isolated bundle MUST NOT silently downgrade to trusted execution.

#### Scenario: Replay on another host

- GIVEN an isolated bundle reaches a host without its policy.
- WHEN a user asks for replay.
- THEN the report identifies the unavailable boundary without a compiler disagreement.

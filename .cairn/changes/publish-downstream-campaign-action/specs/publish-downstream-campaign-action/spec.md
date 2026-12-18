# Publish a reusable nightly compiler campaign Action

## ADDED Requirements

### Requirement: Retain a bounded downstream campaign
r[downstream_action.contract]

The Action MUST accept explicit lane and compiler identities and retain seed, budget, report schema, and run outcome without repository write access.

#### Scenario: Unavailable lane

- GIVEN a consumer selects a compiler absent from its runner.
- WHEN the nightly campaign starts.
- THEN the result names the missing prerequisite and does not report a wrong result.

#### Scenario: Matching artifact

- GIVEN a supported compiler and frozen seed are available.
- WHEN the consumer runs the Action.
- THEN the retained report identifies that exact compiler, configuration, and seed.

### Requirement: Publish only reviewed group identities on trusted events
r[downstream_action.triage]

The issue job MUST create at most one downstream issue per verified new group. It MUST NOT open an issue for untrusted events or incomplete evidence.

#### Scenario: Repeated group

- GIVEN a trusted run repeats a group with an existing downstream issue.
- WHEN the publisher checks the group index.
- THEN it records the new evidence against that issue without creating a duplicate.

#### Scenario: Read-only event

- GIVEN a fork runs the same campaign.
- WHEN the report becomes available.
- THEN the build retains evidence and no issue-writing token enters the run.

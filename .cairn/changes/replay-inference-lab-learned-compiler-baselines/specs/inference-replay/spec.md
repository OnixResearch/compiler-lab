# Replay two learned compiler results for Inference Lab

## ADDED Requirements

### Requirement: Bind the historical inputs and disclosure policy
r[inference_replay.bound_inputs]

The inventory MUST bind both historical claims to exact file identities and distinguish restricted material from approved export fields.

#### Scenario: Recovered receipt without a bundle

- GIVEN the receipt matches its pinned digest but a referenced bundle is absent.
- WHEN the operator requests replay.
- THEN the inventory names the absent input and no fresh verdict appears for that candidate.

#### Scenario: Restricted export

- GIVEN a restricted log lacks export approval.
- WHEN the operator requests a public manifest.
- THEN the manifest contains only reviewed fields and permitted references.

### Requirement: Compare both fresh verdicts without a model
r[inference_replay.fresh_pair]

The runner MUST preserve both historical records and compare each with a separate fresh check of the same candidate and acceptance stage.

#### Scenario: Paired replay

- GIVEN the bound inputs and pinned checkers are available.
- WHEN the runner replays both candidates without a model.
- THEN the positive needs its original artifact identity and fresh proof while the negative needs the expected assembly rejection.

#### Scenario: Different verdict

- GIVEN a candidate reaches a different stage or verdict.
- WHEN the runner compares the two records.
- THEN it reports the difference without changing the historical record.

#### Scenario: Missing checker

- GIVEN the pinned checker is absent.
- WHEN the runner attempts the negative control.
- THEN it reports the missing prerequisite and does not count a reproduced rejection.

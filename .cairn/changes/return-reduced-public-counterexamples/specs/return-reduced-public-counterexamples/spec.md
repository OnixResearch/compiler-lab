# Return reduced public counterexamples before final selection

## ADDED Requirements

### Requirement: Authorize only open public feedback
r[public_witness.stage]

The adapter MUST derive each reply from a budgeted public `--feedback` submission. It MUST NOT read private scoring inputs, accept a final report as input, or trust a generator-supplied oracle.

#### Scenario: Open comparison

- GIVEN the policy has one feedback call left and the source repeats the last attempt.
- WHEN the adapter submits a public check.
- THEN the ledger charges one attempt and one call before the evaluator runs.

#### Scenario: No budget

- GIVEN the comparison has zero feedback calls left.
- WHEN a generator requests a new witness.
- THEN the adapter refuses before execution and reads no private inputs.

### Requirement: Preserve task semantics and failure identity
r[public_witness.reduce]

Reduction MUST use an ordered subset of authorized public invocations with unchanged task semantics. It MUST confirm every accepted change with the same candidate and independent oracle.

#### Scenario: Independent failing input

- GIVEN one public pair reproduces the same buffer-word mismatch without earlier calls.
- WHEN the reducer checks that pair on the retained bytes.
- THEN it returns that public pair and the confirmed observation index and words.

#### Scenario: Necessary history

- GIVEN an earlier public call changes whether the later mismatch occurs.
- WHEN a trial removes the necessary call.
- THEN the reducer rejects that trial and never reports the shorter list as a witness.

### Requirement: Bound the local model-facing reply
r[public_witness.envelope]

The adapter MUST return at most one typed public witness under frozen time, trial, and byte limits. It MUST NOT send data to a provider or attach raw evaluator files.

#### Scenario: Approved mismatch

- GIVEN the evaluator confirms a public return-word mismatch within all limits.
- WHEN the adapter constructs the local JSON.
- THEN only approved fields and exact unsigned values appear without network access.

#### Scenario: No safe witness

- GIVEN the only confirmed witness exceeds the reply cap or cannot be reproduced.
- WHEN the adapter closes the public check.
- THEN it returns a bounded status without a partial witness, raw output, or private details.

### Requirement: Seal the adapter before private score or replay
r[public_witness.freeze]

The evaluator MUST bind reduction attempts and replies to the original submission. Final freeze MUST close feedback before either private score. Replay MUST NOT authorize another reply or repair.

#### Scenario: Private failure after public pass

- GIVEN a feedback-only fixture passes publicly and the final candidate is frozen.
- WHEN the private check fails and an operator requests another witness.
- THEN the ledger rejects repair and emits no private input, reference, or counterexample.

#### Scenario: Retained replay

- GIVEN a frozen public receipt records candidate, trials, and reply digest.
- WHEN the evaluator checks its receipt without a model.
- THEN it verifies the same reply identity locally without submitting a candidate or sending a reply.

# Export campaign results as JUnit XML and SARIF

## ADDED Requirements

### Requirement: Accept only complete campaign evidence
r[ci_projection.final]

Each projection MUST accept only a supported final `campaign.json` with consistent counts and results. It MUST reject a checkpoint, journal, malformed report or legacy partial report.

#### Scenario: Complete failure

- GIVEN a consistent final report contains two cases and one mismatch.
- WHEN a user selects only JUnit or only SARIF.
- THEN the selected file identifies the report and accounts for both cases without a compiler run.

#### Scenario: Partial evidence

- GIVEN a checkpoint commits all requested cases, or an older campaign report contains fewer results than requested.
- WHEN the exporter checks finality.
- THEN it returns an input error and does not replace a valid output.

### Requirement: Preserve JUnit case verdicts
r[ci_projection.junit]

JUnit MUST distinguish pass, comparison failure, unresolved outcome and execution error. It MUST retain each observation and the original case classification.

#### Scenario: Four cases

- GIVEN four cases record pass, mismatch, unavailable and harness_error.
- WHEN the writer creates the suite.
- THEN it reports four tests, one failure, one skipped case and one error with the original reasons.

#### Scenario: Mixed case

- GIVEN one case contains an unavailable backend and a mismatch.
- WHEN the writer emits the testcase.
- THEN the mismatch remains a failure and the unavailable backend remains visible.

### Requirement: Report findings without invented locations
r[ci_projection.sarif]

SARIF MUST retain failures, unresolved states and errors with their case, backend and phase when recorded. Physical locations MUST refer only to recorded source evidence.

#### Scenario: Witnessed location

- GIVEN a failed observation names an attributable source artifact and line.
- WHEN the writer emits its result.
- THEN the location names that artifact and recorded line.

#### Scenario: Unlocated mismatch

- GIVEN a value witness has no source coordinate and another backend is unavailable.
- WHEN the writer emits SARIF.
- THEN the mismatch has no physical location and a notification identifies the unavailable backend.

### Requirement: Keep text and integer evidence exact
r[ci_projection.encoding]

Both formats MUST escape untrusted text and preserve exact 64-bit seeds and witness words. They MUST NOT convert those numbers through binary floating point.

#### Scenario: Numeric and text boundaries

- GIVEN a seed is 18446744073709551615 and two witness words differ by one above 9007199254740992.
- WHEN both writers serialize text with quotes, ampersands, angle brackets and a control character.
- THEN both readers recover the exact numbers and diagnostic text under the documented encoding.

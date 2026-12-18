# Store campaign history in a derived SQLite database

## ADDED Requirements

### Requirement: Ingest immutable evidence once
r[campaign_history.ingest]

Ingestion MUST version the schema and transactionally index identifiable inputs without changing them. A repeated import MUST NOT duplicate rows.

#### Scenario: Relocated input

- GIVEN the same final report bytes appear in two directories.
- WHEN both inputs enter the index.
- THEN the second import adds no campaign or case counts.

#### Scenario: Conflicting input

- GIVEN a different final report claims the same run key, or a future schema is unsupported.
- WHEN ingestion checks the input.
- THEN the transaction stops with a reason and previous rows remain intact.

### Requirement: Distinguish partial from final runs
r[campaign_history.partial]

The index MUST keep partial runs separate from final rates. It MUST read only the committed journal prefix of an admitted checkpoint.

#### Scenario: Interrupted campaign

- GIVEN a checkpoint commits three of five cases and the journal has a fourth line.
- WHEN a partial-only query selects the run.
- THEN it returns three completed cases of five with no final verdict.

#### Scenario: Final replacement

- GIVEN a matching final report contains all five cases with the same committed prefix.
- WHEN the final report enters the index.
- THEN the final view counts five cases once and the partial view no longer counts that run.

### Requirement: Expose query denominators and unknowns
r[campaign_history.rates]

Rate queries MUST report counts for passed, failed and unknown cases plus their denominator. Filters MUST select run state, date range, lane and measured compiler identity.

#### Scenario: Mixed evidence

- GIVEN a final run has one pass, one failed case with two failures, and two unverified cases.
- WHEN the default query selects all completed cases.
- THEN it reports 1/4 passed, 1/4 failed and 2/4 unknown with original unknown reasons.

#### Scenario: Empty selection

- GIVEN no measured compiler matches the filter.
- WHEN the query calculates the rate.
- THEN it returns no samples and no percentage instead of zero percent.

### Requirement: Compare like measurements
r[campaign_history.measurements]

History queries MUST partition coverage and run time by comparable measurement identity and compiler build. Missing measurements MUST stay distinct from measured zero.

#### Scenario: Comparable samples

- GIVEN two dated runs use the same build, coverage map, workload and timing scope.
- WHEN the operator requests their series.
- THEN each point names its run, date, coverage numerator and denominator, time and units.

#### Scenario: Changed map

- GIVEN a new compiler build changes the region map and has no duration.
- WHEN the operator selects both builds.
- THEN the query separates the coverage series and reports unknown duration for the new build.

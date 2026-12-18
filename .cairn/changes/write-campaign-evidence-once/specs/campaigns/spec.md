# Store each campaign case once before final publication

## ADDED Requirements

### Requirement: Bound repeated work as cases complete
r[campaigns.incremental_records]

The campaign writer MUST publish each completed case record once and MUST NOT rewrite earlier case records at each checkpoint.

#### Scenario: Many completed cases

- GIVEN a campaign completes 200 cases.
- WHEN the writer publishes progress after each case.
- THEN it publishes 200 case records and composes the full result list once.

### Requirement: Distinguish partial evidence from the final report
r[campaigns.report_publication]

The writer MUST publish progress only for committed records and expose a complete final report only after its contents are ready.

#### Scenario: Interrupted checkpoint

- GIVEN a case record exists but the next checkpoint is not complete.
- WHEN the process stops.
- THEN the last published checkpoint identifies a readable prefix.
- AND the partial run does not appear as a completed pass.

#### Scenario: Completed report

- GIVEN a campaign includes passing and non-passing cases.
- WHEN the writer publishes campaign.json.
- THEN the report preserves the existing schema, case order, counts, groups, and failure bundle references.

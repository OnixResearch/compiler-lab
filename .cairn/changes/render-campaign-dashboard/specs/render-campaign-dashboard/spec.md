# Render static campaign pages and a local history dashboard

## ADDED Requirements

### Requirement: Show the recorded lane verdicts
r[campaign_dashboard.lanes]

Each static campaign page MUST identify the final report and show passed, failed and unresolved counts by recorded lane. It MUST retain original outcome and backend details.

#### Scenario: Mixed campaign

- GIVEN a lane contains a pass, a mixed failure and an unavailable case.
- WHEN the renderer reads the final campaign without SQLite.
- THEN the table counts each case once and the mixed case lists both backend observations.

#### Scenario: Incomplete input

- GIVEN only a partial checkpoint exists.
- WHEN the operator requests a final campaign page.
- THEN the renderer refuses to present a final verdict.

### Requirement: Place the reduced witness next to both outputs
r[campaign_dashboard.witness]

The page MUST bind the reduced source, reference output and candidate output to the same reduction and comparison. It MUST identify missing, truncated or withheld evidence.

#### Scenario: Bound comparison

- GIVEN a verified reduction contains distinct reference and candidate words on one input.
- WHEN the renderer creates the failure row.
- THEN three labeled panels show that source and both exact outputs with their compiler identities.

#### Scenario: Absent source

- GIVEN only original source exists or the reduction refers to another case.
- WHEN the failure page opens.
- THEN it marks the reduction unavailable without relabeling the original as reduced.

### Requirement: Restrict coverage trends to comparable history
r[campaign_dashboard.trends]

The static dashboard MUST use the history query contract for trends. It MUST show numerator, denominator and scope for each comparable point.

#### Scenario: Two dates

- GIVEN history supplies two points with a common source map, tool identity, lane, workload and metric.
- WHEN the operator selects that series.
- THEN the index shows the dated points and links each to its campaign page.

#### Scenario: Incompatible or absent history

- GIVEN the instrumentation map changes, or no history exists.
- WHEN the dashboard renders.
- THEN it separates the series or shows no history without a fabricated zero or trend.

### Requirement: Keep pages local and reviewed copies separate
r[campaign_dashboard.privacy]

The renderer MUST escape source and logs, restrict file reads to the selected root and make no network requests. Public copies MUST exclude evidence without review.

#### Scenario: Hostile text

- GIVEN a compiler diagnostic contains an HTML script tag.
- WHEN the local page opens offline.
- THEN the tag displays as text and no script runs.

#### Scenario: Private artifact

- GIVEN a bundle contains a symlink outside the evidence root and a private source file.
- WHEN an operator prepares a reviewed public copy.
- THEN the renderer refuses the external read and omits the private source unless approved. The original remains unchanged.

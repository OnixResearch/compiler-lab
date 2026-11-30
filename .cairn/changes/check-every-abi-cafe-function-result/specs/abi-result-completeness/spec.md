# Check each ABI Cafe function result

## ADDED Requirements

### Requirement: Account for each function in each call direction
r[abi_results.complete_pairs]

The checker MUST map exactly one explicit result to each declared function in each pair. It MUST reject incomplete or ambiguous mappings.

#### Scenario: Complete report

- GIVEN each direction contains four distinct declared names and four matching successful results.
- WHEN the checker pairs names and results.
- THEN it accounts for all eight function results.

#### Scenario: One missing row

- GIVEN one pair lists four names but only three results.
- WHEN the checker reads that pair.
- THEN it reports incomplete evidence without a pass.

#### Scenario: Duplicate name

- GIVEN a duplicate replaces one declared name without changing the list lengths.
- WHEN the checker compares the names with the manifest.
- THEN it rejects the incomplete function set.

### Requirement: Derive the verdict from individual results
r[abi_results.derived_verdict]

A pass MUST include successful checks for all declared pairs and functions. Summary flags MUST agree with the checks and MUST NOT replace them.

#### Scenario: Absent result lists

- GIVEN the summary says pass but neither pair contains a result list.
- WHEN the checker evaluates the report.
- THEN it reports incomplete evidence and does not claim a value disagreement.

#### Scenario: Reported value error

- GIVEN one function has an explicit failed comparison and the aggregate says pass.
- WHEN the checker derives the verdict.
- THEN it identifies the failed function and refuses aggregate success.

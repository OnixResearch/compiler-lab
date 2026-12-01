# Report identical teacher bytes across dataset splits

## ADDED Requirements

### Requirement: Compare retained bytes under a shared configuration
r[dataset_overlap.comparison]

A match MUST bind complete teacher identities and byte equality across the train and eval splits. Unusable or incomparable evidence MUST NOT establish novelty.

#### Scenario: Identical artifact

- GIVEN two successful records in opposite splits have matching settings and identical retained bytes.
- WHEN the exporter computes the overlap report.
- THEN the evaluation record names the matching training record.

#### Scenario: No comparable training group

- GIVEN a training artifact has the same digest but uses a different target and no comparable group exists.
- WHEN the exporter checks the evaluation record.
- THEN the result is unknown rather than seen or unseen.

#### Scenario: Missing artifact

- GIVEN a comparison needs a training record whose retained artifact is absent.
- WHEN the exporter cannot establish the absence of a match.
- THEN the evaluation record is not marked unseen.

### Requirement: Preserve structural split membership
r[dataset_overlap.split_policy]

The diagnostic MUST preserve the existing split and structural identities. Its counts MUST distinguish byte overlap from structural novelty.

#### Scenario: Identity-operation fixtures

- GIVEN the frozen export puts rotate by zero and add zero in different splits.
- WHEN their teacher binaries match on the pinned target.
- THEN the report records overlap without moving either record.

#### Scenario: Distinct output

- GIVEN a complete comparable training group contains no matching bytes.
- WHEN the exporter summarizes the evaluation set.
- THEN the record counts as unseen only for that configuration.

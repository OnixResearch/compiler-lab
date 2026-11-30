# Check Octet compiler facts across rustc revisions

## ADDED Requirements

### Requirement: Bind the projection to each compiler session
r[octet_facts.bound_projection]

The bridge MUST retain each raw record, source and tool identities, MIR phase, and explicit mapping for the requested facts.

#### Scenario: Two compiler pins

- GIVEN two pinned collectors emit the agreed projection.
- WHEN the bridge compares the records.
- THEN it keeps both session identities and maps the definition separately from its generic instance.

#### Scenario: Different input or phase

- GIVEN the source digest or pinned MIR phase differs.
- WHEN the bridge checks the comparison request.
- THEN it reports incompatible inputs instead of attributing the difference to the compiler change.

### Requirement: Expose missing observations before an upgrade
r[octet_facts.upgrade_drift]

The comparison MUST check each inventory item against its expectation and refuse complete qualification if an expected fact is missing, opaque, or unsupported.

#### Scenario: The expected facts agree

- GIVEN both supported records contain the required call and generic instance.
- WHEN the comparison checks the fixture.
- THEN it reports agreement for the declared facts only.

#### Scenario: A required call disappears

- GIVEN both compilers build the crate but the candidate omits `run` to `inner::helper`.
- WHEN the comparison checks the expected edges.
- THEN it names the missing edge and retains the candidate record as evidence.

#### Scenario: Incomplete capture

- GIVEN a requested shard is absent or the candidate collector cannot run.
- WHEN the comparison totals the required results.
- THEN it records the cause and does not qualify the candidate.

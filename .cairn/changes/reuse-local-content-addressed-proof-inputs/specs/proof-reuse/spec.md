# Reuse local proof inputs without reusing a verdict

## ADDED Requirements

### Requirement: Bind immutable artifacts to the complete check
r[proof_reuse.bound_relation]

A local evidence lookup MUST match the exact artifact bytes and the ordered relation contract before returning reusable inputs.

#### Scenario: Alias changes

- GIVEN two names refer to the same immutable bytes and check contract.
- WHEN the caller changes only the name.
- THEN the lookup can reuse the same artifacts.

#### Scenario: Different obligation

- GIVEN the subjects stay the same but the direction or observation profile changes.
- WHEN the caller requests the earlier evidence.
- THEN the relation lookup misses.

#### Scenario: Damaged entry

- GIVEN an artifact no longer matches its stored digest.
- WHEN the caller reads the entry.
- THEN the lookup rejects it before any reuse.

### Requirement: Keep historical evidence separate from acceptance
r[proof_reuse.fresh_verdict]

A gate that specifies a fresh checker run MUST NOT accept a retained verdict in place of that run.

#### Scenario: Fresh check unavailable

- GIVEN the local store contains a matching historical pass.
- WHEN the mandatory checker is unavailable now.
- THEN the report distinguishes retained evidence from the current non-success.

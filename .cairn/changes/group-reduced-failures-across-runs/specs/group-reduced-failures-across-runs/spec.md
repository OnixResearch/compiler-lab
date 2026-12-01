# Group reduced failures across campaigns

## ADDED Requirements

### Requirement: Compare reduced structure and preserve provenance
r[reduced_groups.shape]

The grouper MUST compare versioned canonical shapes of verified reductions with compatible failure predicates. It MUST retain each member and its source, run, case, observation and signature references.

#### Scenario: Renamed locals

- GIVEN two runs reproduce compatible failures with the same reduced operations, types and control flow under different local names.
- WHEN the index compares shape descriptors.
- THEN they have the same shape key and retain distinct member records.

#### Scenario: False match

- GIVEN two observations have the same `failure_groups` digest but different reduced control flow.
- WHEN the index compares their descriptors.
- THEN it does not merge their shapes.

#### Scenario: No verified reduction

- GIVEN a matching signature has no reproduced reduced witness.
- WHEN the index examines that observation.
- THEN it lists insufficient evidence outside verified groups.

### Requirement: Compare measured optimization modes
r[reduced_groups.modes]

A cross-run group MUST distinguish comparable optimization modes from different or incomplete mode evidence. It MUST NOT infer an outcome for an untested mode.

#### Scenario: Matching profile

- GIVEN two matching shapes pass under none and reproduce the selected mismatch under speed on comparable configurations.
- WHEN the index compares the recorded optimization modes.
- THEN it assigns the same advisory group with each build and outcome visible.

#### Scenario: Different or missing mode

- GIVEN another member passes under speed or has no recorded speed trial.
- WHEN the index compares the profiles.
- THEN it separates the different profile and marks the incomplete comparison unknown.

### Requirement: Use witnessed pass evidence only
r[reduced_groups.pass]

A pass-specific subgroup MUST cite measured pass evidence bound to the matching reduced witness and compiler pipeline. Missing evidence MUST NOT identify a pass or prevent base grouping.

#### Scenario: Pass boundary

- GIVEN two compatible members each have a receipt for the same named pass occurrence and transition on their reduced input.
- WHEN the reviewer selects pass subgroups.
- THEN the index lists both members, pass identity and both receipt references.

#### Scenario: Flag without witness

- GIVEN a matching reduction records only `-O2` or a pass receipt from another input.
- WHEN the index lists its base group.
- THEN the member remains visible with unknown pass and no pass-specific match.

### Requirement: Keep groups distinct from bugs
r[reduced_groups.advisory]

The output MUST label groups as advisory and distinguish member counts from case and campaign counts. Existing `failure_groups`, `failure_subgroups` and `failure_signatures` MUST remain unchanged.

#### Scenario: Multiple observations

- GIVEN one case has two failed observations and another campaign adds one matching member.
- WHEN the index summarizes the group.
- THEN it reports three members, two cases and two campaigns without a unique-bug count.

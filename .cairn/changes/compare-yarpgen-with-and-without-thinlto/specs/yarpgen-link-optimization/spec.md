# Compare retained C++ programs with and without ThinLTO

## ADDED Requirements

### Requirement: Bind each object to its compile and link mode
r[yarpgen_link.bound_builds]

The comparison MUST bind the same sources and target to two separate builds. Each executable MUST come from that mode’s two recorded objects and linker invocation.

#### Scenario: Matched builds

- GIVEN the pinned sources and tools match the profile.
- WHEN the runner builds both modes.
- THEN it retains two object identities per mode and the exact link inputs and flags.

#### Scenario: Substituted object

- GIVEN one link input differs from its recorded compile output.
- WHEN the runner checks the object identities.
- THEN it refuses that build before accepting any execution result.

#### Scenario: Unavailable ThinLTO

- GIVEN the ThinLTO linker or a necessary flag is unavailable.
- WHEN the runner attempts the selected mode.
- THEN it records the failed stage without substitution or approval.

### Requirement: Check both modes against the saved observation
r[yarpgen_link.checked_outputs]

An agreement result MUST include successful execution and the saved checksum in each mode. The record MUST support fresh replay without the generator.

#### Scenario: Recorded corpus

- GIVEN all eight retained seeds match their input identities.
- WHEN the runner replays both builds for every seed.
- THEN it reports a per-mode agreement only where the observed checksum matches that seed’s saved value.

#### Scenario: Wrong output

- GIVEN a labeled runner control changes the printed checksum.
- WHEN the checker compares the control result with the frozen value in each mode.
- THEN it records a discrepancy in each mode and does not attribute the control to a compiler defect.

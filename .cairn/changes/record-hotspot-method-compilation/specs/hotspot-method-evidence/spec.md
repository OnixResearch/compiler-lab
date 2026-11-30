# Record HotSpot compilation of the generated method

## ADDED Requirements

### Requirement: Check the same class and model in each launch
r[hotspot_method.shared_class]

The runner MUST bind the tested class, JDK, flags, and ordered expected words. It MUST compare complete outputs separately from tier evidence.

#### Scenario: Bound class

- GIVEN the profile compiles the frozen scalar case once.
- WHEN the runner launches all three modes.
- THEN each mode identifies the same class digest and compares all 116 result words.

#### Scenario: Wrong result

- GIVEN a launch has the expected compilation log but returns a wrong word.
- WHEN the runner compares the output.
- THEN the semantic comparison fails at that row.

### Requirement: Identify target compilation and later runtime events
r[hotspot_method.installation]

A positive C2 installation result MUST identify the exact method, descriptor, compiler, and normal entry. The report MUST distinguish installation from later invalidation.

#### Scenario: Compiled entry

- GIVEN a complete fresh log contains a normal C2 installation for the target method.
- WHEN the runner checks its compile ID.
- THEN it reports installation and any runtime trap or not-entrant event for that entry.

#### Scenario: No qualifying entry

- GIVEN a log contains only a queued task or a compiled entry for another method.
- WHEN the runner checks tier evidence.
- THEN it reports no matching installation despite correct outputs.

#### Scenario: Interpreter control

- GIVEN the explicit interpreter launch matches the model.
- WHEN the runner checks its complete log.
- THEN it records the interpreter control without C2 installation evidence.

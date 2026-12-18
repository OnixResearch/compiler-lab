# Accept only a checker refutation for the Noble wrong fold

## ADDED Requirements

### Requirement: Distinguish refutation from an inconclusive check
r[validation.noble_refutation]

The Noble pilot MUST accept its wrong-fold control only when the pair report records `fail` and the checker verdict is `refuted`.

#### Scenario: Wrong fold rejected

- GIVEN all positive graph checks pass and the pinned checker refutes the wrong pair.
- WHEN the pilot reads the completed pair report.
- THEN the control records the refutation and can contribute to pilot success.

#### Scenario: Checker did not decide

- GIVEN the wrong pair has no report or reports an inconclusive verdict.
- WHEN the pilot evaluates the control.
- THEN the receipt cannot report a pilot pass.
- AND the command exits with a nonzero status.

#### Scenario: Control does not expose the error

- GIVEN the checker accepts the purported wrong pair.
- WHEN the other graph checks pass.
- THEN the pilot still rejects the control.

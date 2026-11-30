# Check tensor rewrites under explicit shape and layout rules

## ADDED Requirements

### Requirement: Check tensor preconditions before a rewrite
r[tensor_rewrites.guards]

The pilot MUST admit a tensor equality only within its declared arithmetic, shape, layout, alias, and resource bounds.

#### Scenario: Rectangular transpose

- GIVEN the matrix dimensions are 2 by 3 for A and 3 by 4 for B, with supported strides.
- WHEN the experiment proposes the transposed product.
- THEN the guards bind an output of shape 4 by 2 and its physical index map.

#### Scenario: Unsupported domain

- GIVEN an operand has a floating-point type or incompatible inner dimension.
- WHEN the experiment checks the rule preconditions.
- THEN it refuses the rewrite without claiming equivalence.

### Requirement: Check logical values and physical writes
r[tensor_rewrites.checked_plan]

A scored tensor candidate MUST pass independent checks of contributions, output values, and writes outside the logical output.

#### Scenario: Correct padded output

- GIVEN a candidate uses a checked transpose map and supported padded strides.
- WHEN the independent evaluator and native route execute it.
- THEN both match the reference and leave padding unchanged.

#### Scenario: Wrong physical map

- GIVEN a candidate has the expected logical shape but writes a padding word.
- WHEN the checker inspects its schedule and output.
- THEN the candidate earns no correctness or cost win.

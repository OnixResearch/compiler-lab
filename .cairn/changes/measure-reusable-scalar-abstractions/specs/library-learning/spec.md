# Measure the full cost of a learned scalar library

## ADDED Requirements

### Requirement: Charge the entire library and its calls
r[library_learning.total_cost]

The comparison MUST freeze each library before scoring and include its complete encoded cost in the corpus total.

#### Scenario: Useful shared term

- GIVEN several unseen programs use a frozen definition.
- WHEN the scorer computes the total.
- THEN it counts the definition once and every use including arguments.

#### Scenario: False local saving

- GIVEN one shorter call costs more after its definition is included.
- WHEN the scorer compares the full encoding with the no-library baseline.
- THEN it reports no compression win.

### Requirement: Check the meaning of expanded programs
r[library_learning.expansion]

The scorer MUST withhold semantic credit unless a typed expansion matches the source or a declared equivalence check accepts the pair.

#### Scenario: Exact expansion

- GIVEN a typed helper expands to the original expression without capture.
- WHEN the scorer verifies the source and expansion.
- THEN the scorer can include its cost in the checked result.

#### Scenario: Incorrect expansion

- GIVEN a helper exchanges the operands of subtraction.
- WHEN the expansion differs and the checker refutes the pair.
- THEN the program does not count as a checked compression win.

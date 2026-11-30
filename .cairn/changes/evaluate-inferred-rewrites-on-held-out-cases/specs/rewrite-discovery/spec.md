# Compare inferred scalar rewrites on held-out cases

## ADDED Requirements

### Requirement: Freeze discovery before scoring
r[rewrite_discovery.frozen_split]

The experiment MUST bind the training families, held-out families, rule set, cost function, and evaluation budgets before scoring.

#### Scenario: Independent comparison

- GIVEN the corpus manifest assigns disjoint structural families.
- WHEN the runner evaluates the frozen strategies.
- THEN each strategy receives the same held-out terms and evaluation limits.

#### Scenario: Overlap or drift

- GIVEN a held-out family enters training or the frozen rules change.
- WHEN the runner opens the scored corpus.
- THEN it refuses the comparison and records the changed identity.

### Requirement: Count checked improvements over greedy
r[rewrite_discovery.checked_win]

The report MUST count a win only for a lower-cost held-out candidate with a successful equivalence check against its source.

#### Scenario: Strict improvement

- GIVEN the candidate costs less than the greedy result.
- WHEN the checker accepts both directions for the exact candidate pair.
- THEN the row counts as one checked win.

#### Scenario: No evidence of a win

- GIVEN a candidate ties greedy or its checker result is absent or inconclusive.
- WHEN the runner totals the scored rows.
- THEN it distinguishes the cause and does not count the row as a win.

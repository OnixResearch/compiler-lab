# Compare Noble rewrite strategies on held-out graphs

## ADDED Requirements

### Requirement: Freeze a separate Noble graph comparison
r[noble_quality.frozen_graphs]

The experiment MUST bind disjoint graph families, both strategies, a common search budget, and the measurement contract before it scores a graph.

#### Scenario: Equal comparison

- GIVEN the split, rule sets, and new contract are frozen.
- WHEN the runner scores both strategies.
- THEN both receive the same held-out graph bytes and limits.

#### Scenario: Family overlap

- GIVEN a scored family appears in the training inventory.
- WHEN the runner checks the split.
- THEN it refuses the comparison before search.

### Requirement: Distinguish a valid rewrite from faster machine code
r[noble_quality.checked_code]

The report MUST retain graph, lowering, LLVM, and native results separately. Only eligible pairs with different code and separated faster samples can count as speed gains.

#### Scenario: Identical final bytes

- GIVEN both strategies pass the semantic checks.
- WHEN the resulting machine code is identical.
- THEN the report records identical code and claims no speed gain.

#### Scenario: Missing relation

- GIVEN the certificate or LLVM relation is absent despite equal native samples.
- WHEN the runner checks eligibility.
- THEN it names the missing relation and keeps the pair out of the speed comparison.

#### Scenario: Overlapping timings

- GIVEN eligible pairs emit different code under matching settings.
- WHEN the sample ranges overlap.
- THEN the report retains both sample sets without a speed gain.

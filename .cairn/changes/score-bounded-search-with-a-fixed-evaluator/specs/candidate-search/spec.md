# Score bounded candidate search with a fixed evaluator

## ADDED Requirements

### Requirement: Freeze the evaluator and protect the scored inputs
r[candidate_search.fixed_contract]

The search experiment MUST bind an immutable evaluation contract before feedback and keep private cases outside the proposer boundary.

#### Scenario: Public feedback

- GIVEN the experiment freezes the checker and disjoint input sets.
- WHEN a proposer submits a typed term for feedback.
- THEN the response uses only public cases and consumes its declared budget.

#### Scenario: Evaluator drift

- GIVEN the checker or cost model changes after the first attempt.
- WHEN the experiment prepares final scoring.
- THEN it refuses the changed contract and records the affected identity.

### Requirement: Score only sealed candidates under the fixed budget
r[candidate_search.final_once]

The evaluator MUST score the sealed first and final submissions without permitting further search on private results.

#### Scenario: Valid improvement

- GIVEN a final candidate passes the declared checks and costs less than the first.
- WHEN the evaluator scores both sealed terms on the same private tasks.
- THEN the report retains both outcomes, costs, and attempt counts.

#### Scenario: Cheap but incorrect

- GIVEN a candidate costs less but fails its correctness check.
- WHEN the evaluator calculates the result.
- THEN it records the failure and gives no cost win.

#### Scenario: Second final call

- GIVEN the final score already exists.
- WHEN the proposer requests another private evaluation.
- THEN the evaluator refuses and reveals no more scored inputs.

#### Scenario: Full search budget

- GIVEN public search used the last permitted attempt and no final score exists.
- WHEN the evaluator seals the selected term.
- THEN it can score that term once without granting another search attempt.

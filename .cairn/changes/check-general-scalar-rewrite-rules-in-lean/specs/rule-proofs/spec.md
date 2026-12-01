# Check general scalar rewrite theorems in Lean

## ADDED Requirements

### Requirement: Bind proof admission to the frozen rule
r[rule_proofs.bound_theorem]

The rule checker MUST accept only a proof of the frozen proposition in the declared environment and observation profile.

#### Scenario: General proof

- GIVEN the proposition quantifies over both 64-bit input words.
- WHEN the checker accepts a proof of the exact declaration with permitted axioms.
- THEN the receipt identifies the source rule and its final-word scope.

#### Scenario: Weaker theorem

- GIVEN a candidate adds the hypothesis that the second word is zero.
- WHEN the checker compares the candidate declaration with the frozen proposition.
- THEN the proof receives no credit for the general rule.

#### Scenario: Different observation

- GIVEN a consumer asks for preservation of every step checksum.
- WHEN the available theorem covers only the final word.
- THEN the consumer cannot use that theorem as a checksum proof.

### Requirement: Keep proposed proofs separate from checked evidence
r[rule_proofs.fresh_check]

The rule checker MUST record fresh results from every mandatory checker and refuse proofs that depend on undeclared axioms.

#### Scenario: Untrusted proof

- GIVEN the candidate proof depends on sorryAx.
- WHEN the checker audits the declaration and dependencies.
- THEN the rule is not admitted.

#### Scenario: Missing checker

- GIVEN an earlier receipt reports success.
- WHEN one mandatory checker cannot run now.
- THEN the current attempt records non-success without claiming a new proof.

# Tasks

## Phase 1: Implementation

- [ ] [serial] Define a separate frozen Noble contract with graph family IDs, strategy pins, budgets, tool identities, and workload. r[noble_quality.frozen_graphs]
- [x] [serial] Consume each producer bundle, check the distinct relations, and compare eligible code and timing evidence in graph ID order. r[noble_quality.checked_code]

## Phase 2: Verification

- [x] [serial] Exercise equal budgets, family overlap, and changed source digests. Preserve the original #107 contract. r[noble_quality.frozen_graphs]
- [ ] [serial] Replay the control fold, a wrong fold, and both held-out strategies. Check missing relations, identical bytes, and overlapping times. r[noble_quality.checked_code]

## Blocker

The Noble producer cannot certify the inferred scalar XOR rule.
The graph IR has no `i64.xor` node. The `ngraph-cert/3` rule set has no XOR cancellation rule.
`validation/noble_quality/producer-gap.json` records the exact source gap and the smallest producer change.
The smallest change is one `I64Xor` op and one `cancel-shared-xor` rule. The existing `aux` field names the surviving node.
The validator refuses the proposed rule as `unsupported-certificate-profile`.

Five tests pass. The new test is `test_inferred_xor_rule_is_outside_the_certificate_profile`.
The live producer export stays open until Noble adds the XOR opcode and the cancellation rule.

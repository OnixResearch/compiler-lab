# Score bounded candidate search with a fixed evaluator

## Decisions

Before the first attempt, bind the task manifest, evaluator, word semantics, checker, cost model, split, seeds, and budgets. Use the same identities and attempt caps for competing proposers. Give an external proposer only the grammar, public cases, and its public feedback.

Record each attempt, candidate digest, feedback call, rejection, and cost. Invalid and repeated submissions consume an attempt. Select the final candidate from public results using a fixed tie rule. Seal its bytes before private scoring. Never send private results back into search.

Keep correctness, structural cost, and search expense separate. A wrong, unsupported, or inconclusive candidate cannot win on cost. Replay from the frozen submissions without contacting the proposer.

## Rejected Alternatives

A score that the proposer supplies is not an evaluation. Letting the proposer change the checker or repeatedly query the private cases would change the question under test.

## Verification

Compare identity with a valid lower-cost candidate and an invalid low-cost candidate. Check budget exhaustion, a changed evaluator digest, and a second final call. Replay the first and final submissions under the same frozen contract.

## Risks and Limits

A split on disk alone cannot hide private inputs from a process with the same access rights. Use a separate access boundary for external proposers or decline that run.

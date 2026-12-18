# Measure the full cost of a learned scalar library

## Decisions

Pin the discovery tools, encoding, grammar, allowed equations, budgets, and structural splits. Give each definition typed parameters and an acyclic dependency list. Do not change a learned definition after the holdout opens.

Use a versioned prefix encoding. Charge each frozen definition once, including its parameters and body. Charge every program, call, argument, and reference. Use the same encoding for the no-library baseline. Retain byte totals for definitions and programs separately.

Expand each call without variable capture. Compare the expanded term with the original typed term. If they differ, check the emitted pair under the declared word semantics before crediting the compression.

## Rejected Alternatives

Counting call-site nodes alone gives a false saving when an expensive helper appears once. Counting e-graph matches alone does not establish the meaning of the expanded program.

## Verification

Include a repeated pattern with net savings, an expensive single-use helper, and a helper with an incorrect argument order for subtraction. Replay the frozen libraries on an unseen family. Report a tie or net loss without discarding it.

## Risks and Limits

The cost describes the chosen encoding and corpus. It is not a machine code or execution cost. A pair check applies only to its emitted modules.

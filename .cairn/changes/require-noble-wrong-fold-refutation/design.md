# Accept only a checker refutation for the Noble wrong fold

## Decisions

Preserve `checker.outcome` from `validate llvm-pair` in the pilot result. For this undeclared wrong pair, expect top-level `fail` with checker outcome `refuted`. Keep the process status and diagnostic as separate evidence.

An absent or unreadable report, missing verdict, timeout, or unsupported request cannot satisfy the control. A correct fold that passes the pair check cannot serve as the negative witness.

## Rejected Alternatives

Do not match the diagnostic text. Do not interpret a nonzero exit as a counterexample. The pair command uses structured outcomes for distinct causes.

## Verification

Use the retained wrong-fold fixture as the positive control for refutation. Check cases with no report, an inconclusive verdict, a timeout, and a sound pair. Inspect both the receipt and the process exit.

## Risks and Limits

The pilot checks the emitted LLVM modules. A checker refutation does not validate the producer that translates the graph into LLVM.

# Test new semantic witnesses on the selected backends

## Decisions

Bind the parent case digest, evaluator, selected backend configuration, and profile version. Trace the original input rows in order. Charge those evaluations to a baseline counter bounded by the saved-case input limit. Keep the declared search budget for other distinct candidate rows. Report both counts.

Start search coverage with the baseline target set. Retain witnesses only for targets outside that set. A target stays unresolved only if neither set reaches it. Preserve a stable order for witnesses that cover the same targets.

Use a separate backend row limit. Build a child case with the original steps, observation, and buffers, but only the selected witness inputs. Never append witnesses to a full 128-row parent. Record omitted rows as untested. Compare each return word and every output buffer word with the model.

Retain the parent identity, child case, configuration, expected words, and fresh backend observations. Replay the child without another search. A model trace describes the reference path, not the internal path of the compiled program.

## Rejected Alternatives

Increasing the search budget does not supply missing saved rows. A witness count in a campaign report does not show that a backend executed any of those rows.

## Verification

Use seed 1 at size 24. The saved pair `[65, 12297829382473034410]` takes the branch at step 5. Reuse the [wrong-arm control](../../../tests/test_semantic_coverage.py) for an error visible only on a new witness. Check output-buffer differences and an exhausted execution budget separately.

## Risks and Limits

Backend execution costs more than model evaluation. Keep both limits explicit. A timeout, missing backend, or omitted row cannot establish agreement.

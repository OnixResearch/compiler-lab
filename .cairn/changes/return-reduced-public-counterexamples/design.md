# Return reduced public counterexamples before final selection

## Decisions

1. The adapter runs at the trusted public feedback stage. Accept a comparison handle and candidate source, not an arbitrary report path. Check the public partition, semantic identity, candidate digest, open ledger, and budgets. Never load scored rows to decide whether an input is public. Use positive membership in the frozen public partition.
2. Use one normal `--feedback` submission for each model-visible reply. Reserve the attempt and feedback call before evaluation, even for repeated source or a failed check. Keep the first source and each later submission identity. Preserve the existing rule for final reuse of the last source. Do not allocate a second repair budget.
3. Pick the first reproducible output mismatch in frozen variant, input, and observation order. Use the [existing observation contract](../../../src/native_candidate/runner.rs): return word, then output words by index, with the declared reset state. Compute expected words with the independent case evaluator. Accept only checked, typed observations from the isolated public run.
4. Reduce the witness, not the program. Keep schema, op order, constants, ABI, target, artifact bytes, buffer contents and lengths, and reset rules unchanged. First try the single failing public invocation. If it needs context, remove contiguous chunks of earlier public invocations in a fixed largest-first order. Keep surviving invocations in their original order.
5. For each smaller valid input list, check the same bytes under the same isolation. Accept a reduction only if the same original public invocation fails at the same return or buffer index with the same expected and actual words. Do not change input values or create new inputs. Record every trial identity and outcome. The result is the smallest confirmed witness found by that procedure, not a global minimum.
6. Freeze the reduction version, chunk order, maximum of 16 replay trials, one-witness limit, and 4096-byte reply cap in the comparison policy. Apply the existing per-run timeout and a total adapter deadline fixed before submission. Count internal trials separately from external calls. They cannot change the candidate or return intermediate replies. Stop on a nonreproducible result, exhausted time, or lost isolation.
7. Return versioned local JSON. Include only a public prompt handle, attempt index, candidate digest, outcome enum, and an optional witness. A witness identifies the public inputs and any necessary prefix, buffer setup, output index, expected word, and actual word. Encode words as validated unsigned decimal strings. Do not return seeds, raw stdout, tool diagnostics, source paths, free-form metadata, score identities, or bundle links.
8. A pass returns no witness. Malformed assembly, ABI failure, timeout, or missing isolation returns only the approved public status. If no confirmed witness fits the cap, return `witness_unavailable`. Never truncate a necessary prefix or fabricate an output comparison.
9. The evaluator records the comparison identity, submission number, source digest, and byte digest in its private audit record. It adds the public variant, original witness, trial order, limits, and reply digest. A failed assembly has no byte digest. Reproduce the public selection offline from that frozen evidence. Verify public and final replay in separate modes, without a new attempt or a model call.
10. Serialize feedback emission with final closure under the comparison lock. Final selection closes the adapter before either private score can be read. Cancel or suppress any pending public reply at closure. Neither final execution nor replay can reopen feedback, return a witness, or select a replacement.
11. Write only the local reply to a clean output boundary. No provider SDK, network transport, automatic prompt update, archive handoff, or evaluator mounts for an external model. An operator can inspect and explicitly supply the public reply and compilation prompt. Owner-only paths do not isolate a generator under the same account.

## Rejected Alternatives

Do not filter a final report by field name or reduce a counterexample from a private failure. Do not use the general [case reducer](../../../src/reduce.rs) to delete program steps. Those choices would change the data boundary or the compilation task.

## Verification

Use the [wrong-result and buffer fixtures](../../../src/native_candidate/fixtures/) for deterministic scalar and output-word witnesses. Use [the two-stage smoke scenarios](../../../nix/native-candidate-smoke.py) for repair within budget and public overfit. Check identical reply bytes on evaluator audit replay, a state-dependent prefix, strict caps, exhausted calls, and refusal after freeze. Use a private marker and a forbidden-file access trap to check disclosure without a provider.

## Risks and Limits

A correct reduction can still need multiple public calls to reproduce candidate state. Never claim a one-input failure without a check. The public receipt explains only a selected mismatch, not equivalence or private agreement.

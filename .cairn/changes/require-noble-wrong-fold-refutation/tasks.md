# Tasks

## Phase 1: Implementation

- [x] [serial] Retain the structured checker verdict in the pair result. Keep missing and malformed evidence distinct from refutation. r[validation.noble_refutation]
- [x] [serial] Use the explicit negative verdict in the pilot result and document it in docs/validation.md. r[validation.noble_refutation]

## Phase 2: Verification

- [x] [serial] Check a valid refutation and the absence of a refutation for a sound pair. r[validation.noble_refutation]
- [x] [serial] Check the receipt and exit status for absent, malformed, timed-out, and unverified pair evidence. r[validation.noble_refutation]

The old pilot exited 0 when the wrong-pair command exited 2 without a report. The corrected pilot exited 1 for the same control.
Alive2 verified all three expected pairs and refuted the wrong fold. The counterexample `[8, 3]` reproduced on the emitted LLVM modules.

The pilot also exited 1 for a malformed report, a timeout, an unproved relation, a concrete disagreement without Alive2, and a sound control pair.
All three expected pairs passed in each run.

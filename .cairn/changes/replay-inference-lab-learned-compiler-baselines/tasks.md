# Tasks

## Phase 1: Implementation

- [x] [serial] Bind the checkout, receipt, case identities, bundles, target, and tool pins in a restricted manifest. Define an explicit export list. r[inference_replay.bound_inputs]
- [x] [serial] Invoke the pinned replay command for each candidate. Record the historical and fresh stages, proof identity, verdict, and missing prerequisites. r[inference_replay.fresh_pair]

## Phase 2: Verification

- [x] [serial] Check missing and changed inputs. Confirm that the public manifest excludes unapproved fields and file contents. r[inference_replay.bound_inputs]
- [ ] [serial] Replay the Qwen positive and DiffusionGemma negative without model access. Check a different verdict and a missing checker separately. r[inference_replay.fresh_pair]

The private checkout and exact historical artifacts need operator-supplied paths. No fresh historical verdict is available.

Eleven tests passed with synthetic receipts and bundle controls.

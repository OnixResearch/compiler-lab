# Tasks

## Phase 1: Implementation

- [x] [serial] Bind the checkout, receipt, case identities, bundles, target, and tool pins in a restricted manifest. Define an explicit export list. r[inference_replay.bound_inputs]
- [x] [serial] Invoke the pinned replay command for each candidate. Record the historical and fresh stages, proof identity, verdict, and missing prerequisites. r[inference_replay.fresh_pair]

## Phase 2: Verification

- [x] [serial] Check missing and changed inputs. Confirm that the public manifest excludes unapproved fields and file contents. r[inference_replay.bound_inputs]
- [x] [serial] Replay the Qwen positive and DiffusionGemma negative without model access. Check a different verdict and a missing checker separately. r[inference_replay.fresh_pair]

The Qwen positive proof completed in 1408 seconds with 33 rejected controls. The fresh proof identity differs from the historical identity. The original artifact identity matches. The DiffusionGemma negative reproduces `malformed_assembly`. A missing checker returns `unverified` and names the absent tool.

Eleven tests passed with synthetic receipts and bundle controls.

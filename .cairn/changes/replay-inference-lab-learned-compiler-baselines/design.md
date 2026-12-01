# Replay two learned compiler results for Inference Lab

## Decisions

Use an operator-supplied checkout. The SHA-256 of `acceptance.json` at the stated revision is `bcfe2cef456e5971ce73bd58200f249eb13dcd46601d25ca7b5d0a8b43849779`. Inventory the actual candidate bundles, case, ABI, checker, isolation profile, and proof inputs. List absent files separately. A tracked receipt does not imply that its referenced bundles exist.

Use the [native candidate replay interface](../../../docs/workflows.md#compare-feedback-with-a-first-attempt) of the pinned CLI on a supported host. Run each candidate in a new output directory without a model call or source repair. Compare the expected stage and verdict with the fresh record. A historical proof claim needs a fresh proof for the same artifact.

Keep source paths, prompts, logs, and candidate bytes in restricted storage. The export step uses a reviewed list of permitted fields and references. The replay itself must not publish files.

## Rejected Alternatives

Do not regenerate a candidate to replace a missing bundle. A new model output is a new experiment. Do not use a missing checker as evidence of the expected assembly rejection.

## Verification

Replay the positive and negative bundles. Compare both stage records and the accepted artifact identity. Substitute one input and remove one prerequisite in separate controls. Check the export against the reviewed list.

## Risks and Limits

A missing compatible checker, proof root, bundle, or isolation host can prevent a fresh result. Keep that cause separate from historical acceptance and rejection.

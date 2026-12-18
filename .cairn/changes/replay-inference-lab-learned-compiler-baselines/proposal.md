# Replay two learned compiler results for Inference Lab

## Why

[Inference Lab #9](https://github.com/OnixResearch/inference-lab/issues/9) records an artifact recovery gate. The local `research/learned-compiler` branch at `6f4e316d20893ac41eb1737e59d6f1359de9a418` contains `acceptance.json`, `corpus.lock.json`, and `identities.lock.json`. Their presence does not reproduce either experiment.

## What Changes

Prepare a restricted input inventory and replay one accepted Qwen artifact and one DiffusionGemma assembly failure without a model. Return a separate replay record for each historical result.

## Impact

Inference Lab owns the model and experiment history. Compiler-lab owns candidate checks, proof admission, and replay. A reviewed manifest can identify the results without publication of the private checkout.

## Out of Scope

No training, new generation, public upload, model weights, or change to the original acceptance criteria.

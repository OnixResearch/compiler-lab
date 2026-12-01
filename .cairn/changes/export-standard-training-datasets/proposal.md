# Export Parquet teacher data and public evaluation prompts

## Why

The [dataset writer](../../../src/dataset.rs) groups cases by program structure. Its record tree contains both teacher labels and private evaluator files. A reader cannot safely publish that tree as a training dataset.

## What Changes

Add an optional offline conversion from a completed tree to two Parquet configurations. Publish training examples with labels and evaluation prompts without labels. Document the local Hugging Face Datasets loader, schemas, and split map.

## Impact

Keep the directory export and its comparison workflow unchanged. Use the [split and disclosure contract](../../../docs/workflows.md#dataset-export-and-native-candidates) and the [byte overlap report](../../../src/dataset/overlap.rs) as inputs. The portable release has no dependency on paths in the original tree.

## Out of Scope

No new teacher, split, private score inputs, model call, Hub upload, or trainer. Structural separation does not establish byte novelty.

# Report identical teacher bytes across dataset splits

## Why

The [dataset exporter](../../../src/dataset.rs#L457-L469) assigns splits by operation group. In a constructed export, `rotate_left(x, 0)` went to evaluation. Its `final.bin` matched nine training records, including `x + 0`.

## What Changes

Keep the structural split. Add an artifact comparison that shows which evaluation records share exact teacher bytes with training records under the same compiler configuration.

## Impact

Consumers can distinguish an unseen operation group from an unseen output binary. This diagnostic uses teacher artifacts, not private scoring inputs or labels.

## Out of Scope

No new split algorithm, record removal, semantic equivalence verdict, or estimate of overlap in a natural corpus.

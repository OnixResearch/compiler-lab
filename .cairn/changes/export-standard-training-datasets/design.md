# Export Parquet teacher data and public evaluation prompts

## Decisions

1. Read an explicit inventory from the tree report. Validate the record schema, record digest, semantic identity, structural identity, split rule, target configuration, and teacher outcome. Refuse an incomplete export instead of silently dropping records. Do not enumerate record directories for publication.
2. Preserve the source group assignment. The first 16 hexadecimal digits of the structural digest determine the residue for the declared modulus. Residue zero selects `eval`. Preserve order and constants in the semantic identity, not in the split key. Sort rows by semantic identity within each split.
3. Write `data/teacher/train-*.parquet` and `data/prompts/test-*.parquet` under a new release root. Map tree `eval` to loader split `test`. Use separate schemas so the evaluation table has no answer column. Include Parquet files with the declared schema even for an empty split.
4. Supply a dataset card with `configs` and explicit `data_files` split patterns. Document `load_dataset(release_dir, "teacher", split="train")` and `load_dataset(release_dir, "prompts", split="test")`. Neither configuration uses a custom loader or a network service. A versioned manifest lists relative shard names, row counts, digests, split rule, and writer version.
5. Common fields include program and group identities, canonical source, ordered specification, ABI, entry, triple, and features. Map operation variants to tagged Arrow structs with typed operands and lists. Store unsigned words as Parquet unsigned 64-bit integers and Arrow `uint64`. Specify nullability, variant tags, list order, UTF-8 text, and binary fields in the schema. Reconstruct the original canonical specification before its identity check.
6. Training rows add byte directives, binary `final_bytes`, byte digest, and teacher configuration. Compare retained bytes with the record and `final.bin`. A mnemonic label needs an admitted exact-byte roundtrip. It cannot replace the byte label. Do not expose a label through the prompt object.
7. Preserve the comparable-configuration `seen`, `unseen`, and `unknown` counts in the manifest. Use only the status enum as an evaluation annotation outside the prompt. Never export a matching training identity, reference digest, assembly, byte count, or teacher IR for an evaluation row. Keep the detailed overlap report local.
8. Construct each public field from a positive field list. Do not copy opaque JSON records, metadata, free-form failure details, or source paths. Read no checker, feedback vectors, private partition, ledger, or replay bundle. Refuse any path traversal or link from an input artifact into evaluator storage. Stage and validate all release files before publication.

## Rejected Alternatives

A recursive copy can expose `evaluator/scored.json`. Removing selected columns after a generic import can leave answer data in Parquet metadata or new fields. Random row splits can place two members of one structural group in different splits.

## Verification

Use scalar, switch, and bounded-buffer fixtures with repeated semantic identities and group variants. Compare the logical rows from Arrow and Datasets with the original tree. Check exact unsigned constants, ordered steps, byte values, split counts, and all three overlap states. Use the [retained overlap control](../../../validation/dataset_byte_overlap/receipt.json) for a known match. Plant private markers in nested fields and metadata. Inspect all decoded release fields, file metadata, paths, and card contents for disclosures.

## Risks and Limits

Parquet writer versions can change physical bytes without changing logical rows. Record the writer version and file digests. Determinism applies to the frozen tree and schema, not fresh private entropy. Byte equality applies only within the recorded teacher configuration.

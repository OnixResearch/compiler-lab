# Tasks

## Phase 1: Implementation

- [x] [serial] Add the optional tree converter, inventory checks, and stable shard order. r[portable_dataset.tree]
- [x] [serial] Define the column types, versioned manifest, two dataset configurations, and loader examples. r[portable_dataset.schema]
- [x] [serial] Construct separate field lists for prompts, training labels, and evaluation annotations. r[portable_dataset.disclosure]
- [x] [serial] Project overlap status and aggregate counts separately from prompt and teacher fields. r[portable_dataset.overlap]

## Phase 2: Verification

- [x] [serial] Check reversed input order, duplicate cases, missing records, and a changed group. r[portable_dataset.tree]
- [x] [serial] Roundtrip nested cases, empty splits, binary bytes, and words above `2^53` through both readers. r[portable_dataset.schema]
- [x] [serial] Check private markers, hidden teacher digests, extra fields, path escapes, and links into evaluator storage. r[portable_dataset.disclosure]
- [x] [serial] Check seen, unseen, and unknown rows against the local report without an answer lookup. r[portable_dataset.overlap]

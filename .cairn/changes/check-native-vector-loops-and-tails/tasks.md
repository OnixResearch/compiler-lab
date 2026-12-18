# Tasks

## Phase 1: Implementation

- [x] [serial] Add the opt-in batch emitter, frozen case, runtime prefix harness, and complete word comparisons. Preserve the ordinary emitter. r[vector_batches.prefix_words]
- [x] [serial] Bind each Clang build and its loop-specific optimization record to the executed binary. Separate semantic and vectorization results. r[vector_batches.loop_evidence]

## Phase 2: Verification

- [x] [serial] Check lengths zero through 116 in both builds. Detect a wrong final word and a changed suffix word. r[vector_batches.prefix_words]
- [x] [serial] Check the positive loop record and the disabled-vectorizer control. Refuse a record that names a different loop. r[vector_batches.loop_evidence]

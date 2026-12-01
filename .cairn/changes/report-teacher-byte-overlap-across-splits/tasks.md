# Tasks

## Phase 1: Implementation

- [x] [serial] Index validated training artifacts by configuration, digest, and size. Confirm byte matches and retain matching record identities. r[dataset_overlap.comparison]
- [x] [serial] Publish per-record and aggregate overlap results beside the unchanged structural split. r[dataset_overlap.split_policy]

## Phase 2: Verification

- [x] [serial] Check equal bytes, a different target, a changed digest, and a missing artifact. Do not read private scoring inputs. r[dataset_overlap.comparison]
- [x] [serial] Check the constructed identity-operation export and an unmatched artifact. Confirm unchanged split membership and reconciled counts. r[dataset_overlap.split_policy]

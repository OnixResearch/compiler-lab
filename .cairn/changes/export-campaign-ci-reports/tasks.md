# Tasks

## Phase 1: Implementation

- [x] [serial] Validate final inputs before either writer commits its file. r[ci_projection.final]
- [x] [serial] Map case outcomes to terminal elements and compute suite totals from those elements. r[ci_projection.junit]
- [x] [serial] Emit SARIF 2.1.0 results, run totals and notifications with evidence-based locations. r[ci_projection.sarif]
- [x] [serial] Serialize typed fields with lossless integer and text rules for each format. r[ci_projection.encoding]

## Phase 2: Verification

- [x] [serial] Exercise complete, journal-only, legacy partial and inconsistent-count inputs. r[ci_projection.final]
- [x] [serial] Parse four-class and mixed-backend suites and compare all counts and reasons. r[ci_projection.junit]
- [x] [serial] Validate the SARIF schema and inspect records with and without source evidence, including unresolved states and errors. r[ci_projection.sarif]
- [x] [serial] Round-trip the boundary words and hostile text through independent XML and JSON readers. r[ci_projection.encoding]

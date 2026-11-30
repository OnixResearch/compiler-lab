# Tasks

## Phase 1: Implementation

- [x] [serial] Add a versioned operation catalogue, explicit and seeded mask selection, and canonical serialization. r[swarm.mask]
- [x] [serial] Filter all operation tables and fixed shapes. Validate every nested operation at admission. r[swarm.closure]
- [x] [serial] Bind mask metadata to reports, bundles, parent eligibility, replay checks, and reducer predicates. r[swarm.identity]
- [x] [serial] Add a paired full-mask and subset experiment with a fixed budget and recorded stopping rule. r[swarm.cost]

## Phase 2: Verification

- [x] [serial] Compare repeated draws and explicit-list replay. Refuse empty, duplicate, and unknown entries. r[swarm.mask]
- [x] [serial] Exercise singleton shapes, both branch arms, switch defaults, and rejected mutations and reducer proposals. r[swarm.closure]
- [x] [serial] Compare same-byte trials under two masks. Replay a reduced case and reject a swapped parent or mask. r[swarm.identity]
- [x] [serial] Check pair eligibility and reporting for ties, negative differences, timeouts, and a changed budget. r[swarm.cost]

Local evidence:
- Six command tests cover invalid masks, repeated seeded draws, masked replay, changed case bytes, and same bytes under another mask.
- Five catalogue tests and two configuration tests cover canonical records, singleton shapes, fixed switches, and unreached operations.
- A guided decision test rejects another mask and a parent outside the corpus.
- A masked C campaign produced a mismatch. Reduction preserved the original `xor` mask in `reduction.json` and `original/operation-mask.json`.
- Replay of the reduced case reproduced the mismatch and recorded the same mask.
- The paired report contract has three controls for ties, negative differences, timeouts, and a changed budget. No live campaign timing result is claimed.

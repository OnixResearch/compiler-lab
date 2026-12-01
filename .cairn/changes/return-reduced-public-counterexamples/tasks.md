# Tasks

## Phase 1: Implementation

- [x] [serial] Integrate a public-only adapter with the existing comparison lock, partition checks, and ledger. r[public_witness.stage]
- [x] [serial] Implement fixed-order witness reduction with exact public membership, oracle checks, and trace identities. r[public_witness.reduce]
- [x] [serial] Add the versioned local reply schema, bounded trial policy, and operator handoff instructions. r[public_witness.envelope]
- [x] [serial] Record evaluator-only submission identities and serialize reply release with terminal final selection. r[public_witness.freeze]

## Phase 2: Verification

- [x] [serial] Check repeated sources, exhausted budgets, final-report input, and a denied private-file read. r[public_witness.stage]
- [x] [serial] Compare repeated reductions and reject changed inputs, program steps, buffer setup, and failure class. r[public_witness.reduce]
- [x] [serial] Check cap boundaries, invalid observations, unsigned extremes, private markers, and no automatic transport. r[public_witness.envelope]
- [x] [serial] Check closure during a pending reply, changed trace identities, and public and final replay without repair. r[public_witness.freeze]

Local evidence:
- Six library controls cover repeated sources, budgets, caps, invalid observations, private markers, lock contention, and final closure.
- The native fixture test passed for scalar and buffer mismatches, bounded replay, and a changed audit.
- Only `public-handoff/reply.json` is public. Replay does not issue another reply.

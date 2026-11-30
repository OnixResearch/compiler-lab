# Tasks

## Phase 1: Implementation

- [ ] [serial] Integrate a public-only adapter with the existing comparison lock, partition checks, and ledger. r[public_witness.stage]
- [ ] [serial] Implement fixed-order witness reduction with exact public membership, oracle checks, and trace identities. r[public_witness.reduce]
- [ ] [serial] Add the versioned local reply schema, bounded trial policy, and operator handoff instructions. r[public_witness.envelope]
- [ ] [serial] Record evaluator-only submission identities and serialize reply release with terminal final selection. r[public_witness.freeze]

## Phase 2: Verification

- [ ] [serial] Check repeated sources, exhausted budgets, final-report input, and a denied private-file read. r[public_witness.stage]
- [ ] [serial] Compare repeated reductions and reject changed inputs, program steps, buffer setup, and failure class. r[public_witness.reduce]
- [ ] [serial] Check cap boundaries, invalid observations, unsigned extremes, private markers, and no automatic transport. r[public_witness.envelope]
- [ ] [serial] Check closure during a pending reply, changed trace identities, and public and final replay without repair. r[public_witness.freeze]

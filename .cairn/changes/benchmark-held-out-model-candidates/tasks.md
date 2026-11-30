# Tasks

## Phase 1: Implementation

- [x] [serial] Define the lock, evaluator-only inventory, and per-entrant comparison ledgers. r[heldout_board.lock]
- [x] [serial] Seal the schedule and report first and final artifact correctness over every declared case. r[heldout_board.selection]
- [x] [serial] Build and identify the native baseline function and compare admitted callable images. r[heldout_board.baseline]
- [x] [serial] Add the independent timing boundary, matched schedule, interval calculation, and separate size and latency tables. r[heldout_board.timing]
- [x] [serial] Bind the private replay bundle, evidence digests, and summary to the frozen protocol. r[heldout_board.replay]

## Phase 2: Verification

- [x] [serial] Check a common frozen partition and refuse input, ABI, compiler, or budget drift. r[heldout_board.lock]
- [x] [serial] Use wrong-result, correct, and feedback-only fixtures to check eligibility and attempt charging. r[heldout_board.selection]
- [x] [serial] Check inline constants, external data, failed baseline correctness, and changed host identities. r[heldout_board.baseline]
- [x] [serial] Check known paired samples, an interval across one, a missing pair, and a forged completion. r[heldout_board.timing]
- [x] [serial] Replay accepted and failed fixtures without a provider and refuse changed artifacts. r[heldout_board.replay]

Twenty-seven local controls pass. A sealed local bundle now replays one accepted source and one retained failure. The accepted source has a size rank. A changed seal withholds that rank. See [sealed-board-20261130.json](evidence/sealed-board-20261130.json).

The original bundle is at [validation/heldout_leaderboard/sealed](../../../validation/heldout_leaderboard/sealed). It uses the retained eval case, the retained qwen outputs, and an evaluator-derived score partition. That bundle holds no timing policy, so its time rank stays unavailable.

The timed bundle is at [validation/heldout_leaderboard/sealed-timed](../../../validation/heldout_leaderboard/sealed-timed). The independent supervisor at [supervisor.py](../../../validation/heldout_leaderboard/supervisor.py) runs 5 warmup pairs and 30 timed pairs of the accepted and baseline images. The board reports a first and final size rank and a first and final latency rank. The 95 percent interval excludes one for both positions. The host does not hard-pin a CPU and runs other work. The record is [timing-supervisor-20261130.json](evidence/timing-supervisor-20261130.json).

The earlier inspection record is [missing-inputs-20261130.json](evidence/missing-inputs-20261130.json). It stays as the record of the absent owner custody.

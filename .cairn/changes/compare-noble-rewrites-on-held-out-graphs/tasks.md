# Tasks

## Phase 1: Implementation

- [x] [serial] Define a separate frozen Noble contract with graph family IDs, strategy pins, budgets, tool identities, and workload. r[noble_quality.frozen_graphs]
- [x] [serial] Consume each producer bundle, check the distinct relations, and compare eligible code and timing evidence in graph ID order. r[noble_quality.checked_code]

## Phase 2: Verification

- [x] [serial] Exercise equal budgets, family overlap, and changed source digests. Preserve the original #107 contract. r[noble_quality.frozen_graphs]
- [x] [serial] Replay the control fold, a wrong fold, and both held-out strategies. Check missing relations, identical bytes, and overlapping times. r[noble_quality.checked_code]

## Result

The held-out export replays as `replayed`.
The contract, evidence, and report live in `validation/noble_quality/export/`.
All four held-out graphs report `identical-code`.
LLVM 21 `opt -O2` removes the scalar XOR pattern in both strategies.

The strategies therefore emit the same bytes.
No timing row is compared after identical code.
No speed gain is claimed.

## Producer change

The patch is `validation/noble_quality/export/noble-xor.patch`.
Its SHA-256 is `b31ce605f50cf0fdd8261107672555e1f616e772dbd9fbba8ca3d4de0e1bcbf5`.
The base commit is `9b6a8d76c54d26d1670d9837e62edda144d29835`.
The quality corpus commit is `49042340b26f8dfcf75dab7772f0109a9137650c`.
The patch adds `I64Xor`, `i64.xor`, the LLVM xor case, and `cancel-shared-xor` token 16.

The patch adds the Lean theorem `cancel_shared_xor` in `GraphRewriteXor.lean`.
The Rust library check passed on 1.99.0 with `RUSTC_BOOTSTRAP=1`.
The rule test `cancel_shared_xor_rewires_without_replacing_nodes` passed.
Lean 4.29.0 checked the dedicated theorem. The project pin is 4.35.0.
The dedicated model avoids changes to the existing `Node` case splits.

## Commands

Producer export: `cd /tmp/noble-min && NOBLE_XOR_EXPORT=/Users/brittonr/git/compiler-lab/validation/noble_quality/export RUSTC_BOOTSTRAP=1 /nix/store/jk5appy8xmr8jkqk633mhcl6zzb9n0hi-rust-minimal-1.99.0/bin/cargo test -p noble-ngraph --lib write_held_out_export --offline -- --ignored`

Lab export: `/nix/store/0788rbnl2p558jnyjlm2s2f9r5sxpq3h-python3-3.14.6/bin/python3 validation/noble_quality/export.py`

Replay: `/nix/store/0788rbnl2p558jnyjlm2s2f9r5sxpq3h-python3-3.14.6/bin/python3 -m validation.noble_quality.run --root validation/noble_quality --contract export/contract.json --contract-sha256 ec653a90a75912023359cb2e1ea6c3ad42fb1947229637b3f971f88c109f8739 --evidence export/evidence.json --evidence-sha256 3ce82c56b62e5397cd66fa8c9a193b2e88f36ec9fc74c1b6374818d2e62c451e`

Tests: `/nix/store/0788rbnl2p558jnyjlm2s2f9r5sxpq3h-python3-3.14.6/bin/python3 -m unittest tests.test_noble_quality -v`

## Digests

The contract digest is `ec653a90a75912023359cb2e1ea6c3ad42fb1947229637b3f971f88c109f8739`.
The evidence digest is `3ce82c56b62e5397cd66fa8c9a193b2e88f36ec9fc74c1b6374818d2e62c451e`.
The report digest is `184152ac16366f04939ac1c0f076f7f062472da8d89cc70c907a717971430788`.
The patch digest is `b31ce605f50cf0fdd8261107672555e1f616e772dbd9fbba8ca3d4de0e1bcbf5`.

The producer source digest is `3edf536043bf2f85c0ceea4e57117e4e3f7b97284a40d587af5cdece4a9c861b`.
The build digest is `5d6d6eeaeb1f0d52d0bbb83577ea5e8c510cc48958a7313954f9ee43f56a2a78`.
The workload digest is `0bf20f0af685dab49d84737754b34b55568b62a0a70b44445002060811c69c65`.
The tool digest file is `7fed057dad18b17740aa0b9f3ff2fd9f68a515d909bd95f60eff345ccb59b92e`.

## Held-out rows

`add-context` reports `identical-code` with 9 bytes and `488d4701480fafc6c3`.
`fixed-tie` reports `identical-code` with 8 bytes and `4889f8480fafc6c3`.
`multiply-context` reports `identical-code` with 8 bytes and `4889f8480fafc6c3`.
`no-pattern` reports `identical-code` with 12 bytes and `488d043e480faff74831f0c3`.

## Limits

The patch is local. No upstream Noble commit contains it.
The Lean check used 4.29.0, not the project pin 4.35.0.
The Lean theorem uses a dedicated XOR model.
No native x86-64 Linux timing ran on this arm64 host.
No timing row exists because both strategies emitted identical code.

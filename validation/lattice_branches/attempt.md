# Lattice branch attempt

Result: the retained capture passes the checker for both branches.
The checker still reports `unverified` for intake and executor because the
capture cannot prove trusted execution.

## Revisions and roles

- Lattice `1238bf7be29de73d826ce8b0f20085bb380e90b4`
- Choregraph `0b2000edaf86d5a7a8601246afbc0d526f4a2a07`
- Trellis `d65974b14978e1a44b0f5067beb9ef6d83317dc8`
- Toolchain `nightly-2026-07-17`, rustc 1.99.0-nightly (3d50c25bc 2026-07-16)
- Role A decides the choice. Role B owns `x`. Role C owns `y`.
- A local adapter checks each receive and reports `Started`.
- The repository is in memory. The authority returns a fixture identity.

## Commands

The three checkouts are below `/tmp/lattice-attempt.elIJsK`.
The host fetched each pinned revision with `git fetch --depth 1` and extracted
the tree with `git archive`. No repository command changed this worktree.

```sh
rustup toolchain install nightly-2026-07-17 --profile minimal \
  --component clippy --component rustfmt --component rust-src
export CARGO_HOME=/tmp/lattice-attempt.elIJsK/cargo-home
export CARGO_TARGET_DIR=/tmp/lattice-attempt.elIJsK/target
export RUSTUP_TOOLCHAIN=nightly-2026-07-17
cd /tmp/lattice-attempt.elIJsK/lattice-src
cargo metadata --locked --format-version 1
cargo build --locked --lib
```

`cargo metadata --locked` exited 0. `cargo build --locked --lib` exited 0 in
2 minutes 44 seconds. The build set `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_PROFILE_DEV_INCREMENTAL=false` to fit the disk limit.

```sh
export CARGO_HOME=/tmp/lattice-attempt.elIJsK/cargo-home
python3 validation/lattice_branches/driver/run.py \
  --lattice-src /tmp/lattice-attempt.elIJsK/lattice-src \
  --target-dir /tmp/lattice-attempt.elIJsK/target \
  --build-dir /tmp/lattice-attempt.elIJsK/retained-build \
  --capture /tmp/lattice-attempt.elIJsK/capture2 --offline
python3 validation/lattice_branches/check.py validation/lattice_branches/capture
```

The driver printed `driver complete`. The checker exited 1 by design.
The report gives `snapshot_match` for the model. Both branches give `match`
with 10 events.

Left ends with owners `x=C` and `y=C`. Right ends with owners `x=B` and
`y=B`. Both cursor sets are terminal.

## First failure and corrections

The environment set `RUSTUP_TOOLCHAIN=1.99.0`. The first build therefore used
the stable channel. `tile-core` failed with `error[E0554]` at
`#![feature(register_tool)]`. The corrected command sets
`RUSTUP_TOOLCHAIN=nightly-2026-07-17`. No prerequisite remains unmet.

The driver crate needs the `nickel-lang-core` patch from the Lattice workspace.
The driver manifest repeats that patch. Without the patch, offline resolution
stops with `no matching package named nickel-lang-core`.

## Disk

Free space was 8.8 GiB at the start. It fell to 1.2 GiB during the first guarded
build. The host stopped that build before the 1 GiB floor and removed its target
tree. Free space was 9.9 GiB after the successful run.

## Retained files

- `validation/lattice_branches/capture/` holds the projection snapshots, packed
  artifacts, raw sessions, adapter logs, manifest, runtime receipt, and report.
- `validation/lattice_branches/driver/` holds the driver crate and its runner.
- `validation/lattice_branches/normalize.py` writes the manifest and receipt.
- `validation/lattice_branches/test_normalize.py` tests the normalizer.

The raw sessions hold 21 session events each. The normalizer reduces each
session to the 10 fixture obligations. The checker limit of 16 events applies
to the normalized capture.

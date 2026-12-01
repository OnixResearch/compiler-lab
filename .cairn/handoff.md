# Delivery handoff

Snapshot: 2026-11-30 17:30 EST.
Code HEAD: `54da36b9 Add the x86-64 candidate runner support`.
The snapshot holds 110 commits ahead of `origin/main`.
This record adds one documentation commit.
All source and Cairn changes from this session are in HEAD.
The worktree holds this record and `docs/results.md`.
No source change is uncommitted.

## Summary

- Six Cairns have an open task.
- The open task count is 9.
- All other Cairns have a closed task list and a merged implementation.
- The open tasks need an external host, a private input, or a paired release measurement.

The parent merged a Cairn when its change directory and implementation are in HEAD.
The parent merged every open Cairn below.
The task file is the retained record for each Cairn.

## Open Cairns

| Cairn | Open | Local evidence | Unmet gate |
| --- | ---: | --- | --- |
| [admit-linux-model-targets](changes/admit-linux-model-targets/tasks.md) | 1 | AArch64 guest passes eight tests. x86-64 guest builds. clang-19 cannot resolve the bound linker. | An x86-64 clang toolchain with a bound linker. |
| [publish-verified-cli-deliveries](changes/publish-verified-cli-deliveries/tasks.md) | 3 | Local delivery and OCI pin checks pass. PR 286 check run 46511295016 failed before step 1. | Hosted Actions billing for the private repository. |
| [fix-package-ci-selector](changes/fix-package-ci-selector/tasks.md) | 1 | Dry runs select `compiler-lab-0.1.1` for both targets. PR 286 package jobs failed before step 1. | Hosted Actions billing for the private repository. |
| [check-mantle-rebuilds-after-a-dependency-edit](changes/check-mantle-rebuilds-after-a-dependency-edit/tasks.md) | 1 | Seven edit controls pass. Baseline cannot start. No distinct candidate. | Source bundle, distinct candidate, and 11.11 GiB free. |
| [check-optimized-debugger-locations](changes/check-optimized-debugger-locations/tasks.md) | 1 | LLDB creates a target and resolves inline sites. Launch needs a permission. | Interactive `sudo DevToolsSecurity -enable`. |
| [compare-noble-rewrites-on-held-out-graphs](changes/compare-noble-rewrites-on-held-out-graphs/tasks.md) | 2 | Gap record and five tests pass. No XOR opcode or certificate. | Noble XOR opcode and certificate profile. |

## Merged work

The session closed the unsafe audit and the leaked package selector.
It closed the Linux native isolation and campaign worker Cairns with a Debian 13 aarch64 VM.
It merged the dependency policy and the downstream Action.
It merged the campaign journal, the packet exporter, and the mask integration.
It merged the public witness reply, the core profile, and explicit SIMD.
It merged the pinned Lattice traces, the scalar library measurement, the qualified Octet facts, the learned replay pair, the Ruler rewrite run, the timed held-out board, the local amd64 fuzz image, the QEMU target adapter, and the three-sample profile measurement.
It also merged the finished research and validation records.

The full list is:

```sh
git log --format='%h %s' origin/main..HEAD
```

Recent commits:

```text
b734a1d4 Run both pinned Lattice branches and retain the traces
02d17101 Measure reusable scalar libraries on the frozen holdout
7f6bfdb3 Record the current delivery handoff
0e986af2 Close the dependency and campaign journal checks
94405c65 Check explicit i32x4 cases on CLIF, Wasm, and native code
a1b09850 Add dependency, delivery, and campaign policy gates
f67c92ff Add Linux target profiles and refusal evidence
28959f60 Expose the core profile and its command inventory
eae7a32b Run campaign workers inside the Linux boundary
d412164e Close the public witness reply checks
5241c382 Wire operation masks through campaigns and replay
```

## Local verification

| Suite | Result |
| --- | --- |
| Explicit SIMD, release driver, native Clang | 18 passed |
| Operation mask CLI | 6 passed |
| Operation mask core | 5 passed |
| Operation mask configuration | 2 passed |
| Guided mask refusal | 1 passed |
| Public witness library controls | 6 passed |
| Public witness native fixture | 1 passed |
| Lattice projection and normalizer | 11 and 4 passed |
| Lattice branch capture | 10 events match on each branch |
| Scalar library controls | 7 passed |
| Scalar holdout | 147 bytes for each producer, baseline 241 |
| Octet facts | 11 controls and eight facts on both rustc pins |
| Learned replay | Positive proof passes with 33 controls. Negative rejects as malformed assembly. |
| Ruler rewrite | Five tests pass. Two checked wins and one tie. |
| Held-out board | 27 tests pass. Sealed replay and 30 timed pairs match. |
| Local fuzz image | 1000 runs pass. Wrong-result replay exits 77. Service absent. |
| QEMU target adapter | 25 of 25 stages pass on three emulated guests. |
| Core release median | 205.930 s and 62.2 MB default, 148.410 s and 46.0 MB core |
| Linux host controls | Debian 13.8 aarch64: host, refusals, and full controls pass |
| Linux campaign workers | Native campaign and replay pass. Bubblewrap absence returns unavailable. |
| AArch64 target controls | 8 passed, 1 ignored. The x86-64 profile stays open. |
| x86-64 admit | Guest builds. `check-linux.sh` stops at `runner-build` with `toolchain_unavailable`. |
| Bisect controls | 8 passed |
| Dependency controls | 12 passed |
| Downstream Action controls | 4 passed |
| Packet example tests | 6 passed |
| Packet contract tests | 6 passed |
| Validation inventory | 7 passed |
| CI policy | 10 workflows and 3 actions |
| Delivery controls | 4 passed, 1 skipped |

The default and core binaries both build.
The core binary passes CLIF, Rust, C, C++, Zig, and Wasm campaigns.
Each profile replays a bundle from the other profile.
The core binary reduces a default-generated masked C failure and keeps the `xor` mask.
A masked C campaign, its reduction, and its replay all keep the same mask.
A disabled command exits 2 and names its feature.

## External inputs

Hosted Actions billing for the private repository is unavailable here.
An x86-64 clang toolchain with a bound linker is absent for the ABI gate.
The timed board uses a local independent supervisor, not third-party custody.
An interactive `sudo DevToolsSecurity -enable` is not available here.

The Noble XOR opcode and certificate profile are absent.
The Mantle source bundle, distinct candidate, and 11.11 GiB free are absent.
The OCI registry is absent.
The pinned Lattice and scalar producer runs completed here.

## Reproduce the local checks

Use the project Cargo home and the existing target directory:

```sh
export CARGO_HOME="$PWD/.devenv/state/cargo"
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked --lib
cargo test --locked --bin compiler-lab
python3 -m unittest discover -s tests -p 'test_*.py'
python3 nix/check-docs.py
```

The focused commands for each open Cairn are in its task file.

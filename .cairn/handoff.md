# Delivery handoff

Snapshot: 2026-11-30 15:45 EST.
Code HEAD: `b734a1d4 Run both pinned Lattice branches and retain the traces`.
This record adds one documentation commit.
The local `main` branch is 76 commits ahead of `origin/main`.
All source and Cairn changes from this session are in HEAD.
The worktree holds this record and `docs/results.md`.
No source change is uncommitted.

## Summary

- Fourteen Cairns have an open task.
- The open task count is 23.
- All other Cairns have a closed task list and a merged implementation.
- The open tasks need an external host, a private input, or a paired release measurement.

The parent merged a Cairn when its change directory and implementation are in HEAD.
The parent merged every open Cairn below.
The task file is the retained record for each Cairn.

## Open Cairns

| Cairn | Open | Local evidence | Unmet gate |
| --- | ---: | --- | --- |
| [isolate-linux-native-candidates](changes/isolate-linux-native-candidates/tasks.md) | 2 | Darwin refusal and six refusal rows pass. | Eligible Linux AArch64 host. |
| [isolate-linux-campaign-workers](changes/isolate-linux-campaign-workers/tasks.md) | 2 | Three worker tests pass. | Native and JIT worker controls on Linux. |
| [admit-linux-model-targets](changes/admit-linux-model-targets/tasks.md) | 1 | Eight Linux target tests pass. | Live AAPCS64 and SysV AMD64 calls on Linux. |
| [publish-verified-cli-deliveries](changes/publish-verified-cli-deliveries/tasks.md) | 3 | Local delivery and OCI pin checks pass. PR 286 check run 46511295016 failed before step 1. | Hosted Actions billing for the private repository. |
| [separate-core-and-validation-profiles](changes/separate-core-and-validation-profiles/tasks.md) | 2 | Split default: 205 s, 1.32 GB, 62 MB. Core: 146 s, 929 MB, 46 MB. Baseline fails to compile. | A compile-clean baseline and repeated samples. |
| [fix-package-ci-selector](changes/fix-package-ci-selector/tasks.md) | 1 | Dry runs select `compiler-lab-0.1.1` for both targets. PR 286 package jobs failed before step 1. | Hosted Actions billing for the private repository. |
| [execute-target-cases-with-qemu](changes/execute-target-cases-with-qemu/tasks.md) | 3 | Six local target checks pass. | Three pinned QEMU user programs and guests. |
| [exercise-case-semantics-with-libfuzzer](changes/exercise-case-semantics-with-libfuzzer/tasks.md) | 1 | One bounded local run retains its witness. | OSS-Fuzz image and service enrollment. |
| [benchmark-held-out-model-candidates](changes/benchmark-held-out-model-candidates/tasks.md) | 2 | Twenty-seven lock, admission, timing, and replay controls pass. | Supervisor, sealed bundle, and private artifacts. |
| [check-mantle-rebuilds-after-a-dependency-edit](changes/check-mantle-rebuilds-after-a-dependency-edit/tasks.md) | 1 | Seven edit and product controls pass. | Pinned x86-64 Linux tools and a candidate. |
| [check-optimized-debugger-locations](changes/check-optimized-debugger-locations/tasks.md) | 1 | Static locations match. Local and Nix LLDB cannot launch a process. | A working debugger host. |
| [compare-noble-rewrites-on-held-out-graphs](changes/compare-noble-rewrites-on-held-out-graphs/tasks.md) | 2 | Four archive controls pass. | Held-out two-strategy export and certificates. |
| [evaluate-inferred-rewrites-on-held-out-cases](changes/evaluate-inferred-rewrites-on-held-out-cases/tasks.md) | 1 | Five controls pass and Alive2 checks two wins. | Pinned Ruler adapter and grammar. |
| [replay-inference-lab-learned-compiler-baselines](changes/replay-inference-lab-learned-compiler-baselines/tasks.md) | 1 | Fresh negative passes. Positive artifact admitted. Historical proof identity differs. | A complete fresh proof pair. |

## Merged work

The session closed the unsafe audit and the leaked package selector.
It merged the dependency policy and the downstream Action.
It merged the campaign journal, the packet exporter, and the mask integration.
It merged the public witness reply, the core profile, and explicit SIMD.
It merged the pinned Lattice traces, the scalar library measurement, and the qualified Octet facts.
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
| Learned replay | Negative passes, positive admitted, proof identity differs |
| Core release sample | 205 s and 62 MB default, 146 s and 46 MB core |
| Linux target controls | 8 passed, 1 ignored |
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
A Linux AArch64 isolation host is not available here.
A qualified model supervisor and the private artifacts are not available here.
An LLDB entitlement is not available here.

The three QEMU user programs and guest closures are absent.
The OSS-Fuzz image, the Noble held-out export, and the Octet facts are absent.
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

# Tasks

## Phase 1: Implementation

- [x] [serial] Add the Linux selector, prerequisite probe, policy manifest, and explicit refusal path. r[linux_candidate.policy]
- [x] [serial] Bind stage access, ABI checks, object admission, result comparison, and cleanup to one run. r[linux_candidate.admission]

## Phase 2: Verification

- [ ] [serial] Check an eligible host and a host without the necessary namespace support. r[linux_candidate.policy]
- [ ] [serial] Exercise a correct candidate, a wrong result, a denied access, and a deadline on Linux. r[linux_candidate.admission]

The Darwin refusal control passed before assembly or execution. The local ARM64 guest runs Ubuntu 24.04 without the Debian 13 tool closure. No eligible Linux run supplied policy or execution evidence.

## Evidence

The host control runs on any host:

```sh
sh src/native_candidate/check-linux.sh target/debug/compiler-lab --host-control
```

An ineligible host reports `isolation_unavailable` before any tool launch.
The control refuses a `linux-stages` directory, an `isolation-*` stage record, a candidate object, a final byte file, or a tool identity.
The refusal matrix keeps a guest receipt, a missing Bubblewrap, a missing namespace, a denied private read, a missing target tool, and malformed candidate bytes apart.

The refusal rows and the full control need an eligible non-root Linux AArch64 host:

```sh
sh src/native_candidate/check-linux.sh target/debug/compiler-lab --refusals
sh src/native_candidate/check-linux.sh target/debug/compiler-lab
```

No eligible bare-metal host ran these commands.
Native assembly, execution, replay, and timing evidence remain absent.

A Debian 13 arm64 Apple container guest ran the host control, the refusal matrix, and the full control.
The host control passed.
The refusal matrix passed with `missing-namespace` observed.
The full control stopped at the policy probe.
Bubblewrap cannot mount `/proc` in an unprivileged user namespace.
The guest kernel returns `Operation not permitted`.
An earlier source revision also failed with `bwrap: Unknown option --umask`.
The guest is not a bare-metal Linux host, so this result is not native evidence.
[attempt.md](../../../src/native_candidate/attempt.md) records the image identity, package versions, commands, results, and exact errors.
The guest receipt stays excluded evidence.

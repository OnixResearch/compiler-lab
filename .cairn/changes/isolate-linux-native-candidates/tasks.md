# Tasks

## Phase 1: Implementation

- [x] [serial] Add the Linux selector, prerequisite probe, policy manifest, and explicit refusal path. r[linux_candidate.policy]
- [x] [serial] Bind stage access, ABI checks, object admission, result comparison, and cleanup to one run. r[linux_candidate.admission]

## Phase 2: Verification

- [x] [serial] Check an eligible host and a host without the necessary namespace support. r[linux_candidate.policy]
- [x] [serial] Exercise a correct candidate, a wrong result, a denied access, and a deadline on Linux. r[linux_candidate.admission]

The Darwin refusal control passed before assembly or execution. The local ARM64 guest runs Ubuntu 24.04 without the Debian 13 tool closure. No eligible bare-metal Linux run supplied policy or execution evidence.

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

### QEMU Debian 13 guest

A Debian 13.8 aarch64 guest ran the controls as the non-root user `lab`.
The kernel is `6.12.118+deb13-cloud-arm64`.
The guest used QEMU 11.0.1 with HVF on a 4 GiB `virt` machine.
The final binary is `/home/lab/compiler-lab` with SHA-256 `4990925fd0c0444db68e6556c283ced323d8992281cc80a19c91190254afe54f`.
[attempt.md](../../../src/native_candidate/attempt.md) records the image digest, package versions, commands, and paths.

The host control exits 0 and names the host eligible.
The refusal matrix exits 0 and observes `denied-private-read` and `malformed-candidate-bytes`.
With `/usr/bin/bwrap` moved aside, the same matrix observes `missing-bubblewrap` with detail `/usr/bin/bwrap`.
The full control exits 0 with these outcomes.
`correct` and `buffers` pass.
`wrong` returns `mismatch`.
`denied` and `malformed` return `malformed_assembly`.
`deadline` returns `timeout`.
Every stage of `correct` is `verified` with `verified_init_exit` and a policy digest.

The `missing-namespace` row stays `not_observed` on this kernel.
The only `missing-namespace` observation is the excluded Apple-container guest.
The two halves of the policy scenario used those two hosts.

The implemented gate accepts this guest.
It checks Linux, `aarch64`, a non-root user, the target tools, and the declared namespaces.
It does not inspect the hypervisor or the firmware.
The manifest excludes `Apple-container guest receipts` and teacher runs, not QEMU guest receipts.
The admit design still says a guest pass cannot satisfy a native claim.
The receipt is guest evidence, not bare-metal evidence.
The receipts stay under `/tmp/debian13-vm/upload` as `evidence4.tar.gz`, `refusals-nobwrap.json`, and `refusals-nobwrap-evidence.tar.gz`.

# Tasks

## Phase 1: Implementation

- [x] [serial] Route all selected stage types through isolated workers or explicit refusal. r[linux_workers.coverage]
- [x] [serial] Record policy identities in versioned campaign and replay evidence. r[linux_workers.replay]

## Phase 2: Verification

- [x] [serial] Check native and JIT workers, an absent sandbox, a denied read, and descendant cleanup. r[linux_workers.coverage]
- [x] [serial] Compare trusted and isolated results and replay the isolated bundle without its boundary. r[linux_workers.replay]

## Evidence

The worker path uses the host policy from `isolate-linux-native-candidates`.
The validation section records the exact host commands and the refusal rows.
No eligible bare-metal Linux host ran the native or JIT worker controls.
An absent sandbox, a denied read, descendant cleanup, and replay without the policy remained unverified before the QEMU run.
The Debian 13 arm64 Apple container guest does not supply the worker boundary.
[attempt.md](../../../src/native_candidate/attempt.md) records the Bubblewrap `--umask` refusal and the `/proc` mount refusal.
The worker controls stayed unverified before the QEMU run.
Three worker unit tests passed on arm64 macOS. No isolated campaign result exists.

### QEMU Debian 13 guest

A Debian 13.8 aarch64 guest ran the worker controls as the non-root user `lab`.
The kernel is `6.12.118+deb13-cloud-arm64`.
The binary is `/home/lab/compiler-lab` with SHA-256 `4990925fd0c0444db68e6556c283ced323d8992281cc80a19c91190254afe54f`.
[attempt.md](../../../src/native_candidate/attempt.md) records the image, kernel, and commands.

The ignored bin test `lab::isolated_worker::linux::native_campaign_workers` passes in 6.71 s.
The command is:

```sh
COMPILER_LAB_NATIVE_TEST_BINARY=/home/lab/compiler-lab \
  target/release/deps/compiler_lab-<hash> \
  lab::isolated_worker::linux::native_campaign_workers --ignored --nocapture
```

The test compares a trusted and an isolated CLIF campaign.
It compares a trusted and an isolated C campaign.
It checks four effective stages for each isolated case.
It runs the private descendant control and expects a timeout.
It replays the isolated timeout bundle.

The retained isolated campaigns pass:

| Lane | Pass | Effective stages |
| --- | ---: | --- |
| CLIF | 1 | interpreter, none, speed, speed_and_size |
| C | 1 | compile and execute at O0 and O2 |

With `/usr/bin/bwrap` moved aside, the isolated CLIF campaign returns `unavailable`.
The note names `/usr/bin/bwrap`.
A replay of the failure bundle returns `unavailable` at phase `isolation`.
The replay keeps `requested` `linux` and an empty effective policy.
The replay does not fall back to trusted execution.
A replay after the restore returns `pass`.

The implemented gate accepts this QEMU guest.
The admit design still says a guest pass cannot satisfy a native claim.
The receipts are `/tmp/debian13-vm/upload/campaign2-evidence.tar.gz`, `nobwrap-evidence.tar.gz`, and `nobwrap-summary.txt`.

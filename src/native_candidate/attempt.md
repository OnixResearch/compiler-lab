# Linux isolation in an Apple container guest

## Boundary

This try used the Apple container runtime on macOS. The runtime ran a Debian 13 arm64 guest virtual machine. The guest is not a bare-metal Linux host. A guest result is not native host evidence.

The guest kernel is Linux 6.18.5 aarch64. The runtime is Apple container 1.6.1.

## Image and container

- Image: `docker.io/library/debian:13`
- Index digest: `sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2`
- Linux arm64 manifest digest: `sha256:5f7804931eafcc35b5b18ed000c1858c88a5773ff78e1316e6bb6d10d0615fa0`
- Root filesystem diff ID: `sha256:ce12a7779f0f6797952f883bfbfb73bb97fd6f0bfba539360cd1115b9d4339d6`
- Container ID: `linux-isolation`
- Platform: linux/arm64/v8

The guest ran this package set:

| Package | Version |
| --- | --- |
| bubblewrap | 0.12.0-1~deb13u1 |
| clang-19 | 1:19.1.7-3+b1 |
| gcc | 4:14.2.0-1 |
| jq | 1.7.1-6+deb13u4 |
| libc6 | 2.41-12+deb13u5 |
| libc6-dev | 2.41-12+deb13u5 |
| lld-19 | 1:19.1.7-3+b1 |
| llvm-19 | 1:19.1.7-3+b1 |
| musl-dev | 1.2.5-3.1~deb13u1 |

## Work user and mount

The guest started as root. I created user `lab` with uid 1000 and gid 1000. The private work directory `/home/lab/work` has mode 0700 and owner `lab`.

The repository mounted at the same path: `/Users/brittonr/git/compiler-lab`. The host evidence directory mounted at `/evidence`.

The container command is:

```sh
container run -d --name linux-isolation --arch arm64 --dns 1.1.1.1 -c 4 -m 2G \
  -v /Users/brittonr/git/compiler-lab:/Users/brittonr/git/compiler-lab \
  -v /tmp/qemu-work:/tmp/qemu-work \
  -v /tmp/linux-isolation-evidence:/evidence \
  docker.io/library/debian:13 sleep infinity
```

## Shared binary

QemuLinuxAdapter built one Linux arm64 ELF from source at repository HEAD `85041e17`. I reused this binary and did not build a second copy.

- Path: `/tmp/qemu-work/linux-lab/compiler-lab`
- SHA-256: `18e3301894dc37552a6f2b673746d5500ca5e381678293ed0491f1b2c425a2cb`
- Version: `compiler-lab 0.1.1`
- Format: ELF 64-bit LSB pie executable, ARM aarch64, dynamically linked

The adapter receipts stay in `validation/target_runners/linux/receipts/`.

## Namespace support

This command exited 0:

```sh
su - lab -c 'unshare -Ur true'
```

`/proc/self/ns/user` exists. The `user.max_user_namespaces` value is 8508. The kernel has no `kernel.unprivileged_userns_clone` entry.

## Bubblewrap failure

The policy probe creates the user, mount, PID, network, IPC, and UTS namespaces. It then fails to mount a new `/proc`:

```text
bwrap: Can't mount proc on /proc: Operation not permitted
```

The policy record `linux-stages/linux-policy-probe-namespace.json` names the child PID 4207 and the five namespaces. The stage policy record has status `unavailable`.

A direct control confirms the kernel refusal:

```sh
su - lab -c 'unshare -Ur -m --propagation private sh -c "mount -t proc proc /proc"'
```

Exact error:

```text
mount: /proc: permission denied.
```

An earlier source revision passed `--umask 077` to Bubblewrap. Bubblewrap 0.12.0 returned `bwrap: Unknown option --umask`. The current HEAD `85041e17` does not pass this option. The child sets its own umask.

## Controls

All three controls ran in the guest. The evidence directory stays on the host at `/tmp/linux-isolation-evidence`.

### Host control

Command:

```sh
cd /Users/brittonr/git/compiler-lab
TMPDIR=/evidence sh src/native_candidate/check-linux.sh \
  /tmp/qemu-work/linux-lab/compiler-lab --host-control
```

Result: exit 0. The guest root user is ineligible. The control refused before a tool launch.

Detail: `Linux isolation requires a non-root Linux AArch64 host with unprivileged user namespaces and the Debian 13 ARM64 toolchain.`

Evidence: `/tmp/linux-isolation-evidence/compiler-lab-native.NsJ7Vrsd`.

### Refusal matrix

Command:

```sh
su - lab
cd /Users/brittonr/git/compiler-lab
TMPDIR=/evidence sh src/native_candidate/check-linux.sh \
  /tmp/qemu-work/linux-lab/compiler-lab --refusals
```

Result: exit 0. The matrix records six rows.

| Row | Status | Detail |
| --- | --- | --- |
| guest-receipt | not_observed | The target matrix excludes Apple-container guest receipts |
| missing-bubblewrap | not_observed | The host supplies `/usr/bin/bwrap` |
| missing-target-tool | not_observed | The host supplies all selected target tools |
| missing-namespace | observed | `bwrap: Can't mount proc on /proc: Operation not permitted.` |
| denied-private-read | not_observed | The boundary prerequisite is absent |
| malformed-candidate-bytes | not_observed | The boundary prerequisite is absent |

The `missing-namespace` row is the observed row. No row claims native evidence.

Evidence: `/tmp/linux-isolation-evidence/compiler-lab-native.hqeD6lEJ`.

### Full control

Command:

```sh
su - lab
cd /Users/brittonr/git/compiler-lab
TMPDIR=/evidence sh src/native_candidate/check-linux.sh \
  /tmp/qemu-work/linux-lab/compiler-lab
```

Result: exit 1. The first case `correct` failed at the policy probe.

Report values:

- `outcome`: `isolation_unavailable`
- `passed`: false
- `linux_isolation.status`: `unavailable`
- `timings_ms.assembly`: 0
- `timings_ms.execution`: 0
- `detail`: `Linux boundary checks failed for linux-policy-probe: The command exited with code 1: bwrap: Can't mount proc on /proc: Operation not permitted.`

The run wrote no `candidate.o` and no `final.bin`. The probe policy record has `policy_sha256` `072068c20fba63c3bd7151b8dfe511e62adb7052ba8557fb6f8f2d77a0013b36`.

Evidence: `/tmp/linux-isolation-evidence/compiler-lab-native.Jd4owCTp`.

## Script fix

`check-linux.sh` matched the detail `Operation not permitted` as a namespace cause in one branch. The same branch asserted that the detail contains `namespace`. The assertion failed.

I changed `assert_unavailable_before_candidate` to accept an optional alternate marker. The namespace branch now passes `Operation not permitted`. The assertion matches the case classification.

## Consequence

The Linux candidate boundary cannot start in this guest. The first unmet gate is the Bubblewrap policy probe. The guest kernel refuses the `/proc` mount in an unprivileged user namespace.

The runner started no candidate stage. It wrote no assembly record, no object, no execution record, and no replay record. No native policy or execution evidence exists.

The Apple container guest stays excluded evidence. The `excluded_evidence` list in `src/dataset/linux-target-prerequisites.json` names `Apple-container guest receipts`. A guest receipt cannot replace a matching Linux host.

## Retained state

I removed the container `linux-isolation` after the runs. The image `docker.io/library/debian:13` stays for a later try.

The evidence directories stay under `/tmp/linux-isolation-evidence`. The repository mount did not change. This file holds the record. The Cairn evidence sections reference it.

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

# Linux isolation in a QEMU Debian 13 guest

## Boundary

This try used `qemu-system-aarch64` 11.0.1 from the Nix store.
The host used the HVF accelerator on macOS 26.5.2 arm64.
The guest is a virtual machine, not a bare-metal host.
The run records guest evidence. It does not claim native hardware evidence.

The guest properties are:

| Property | Value |
| --- | --- |
| Image | Debian 13.8 genericcloud arm64, trixie 20261130-2678 |
| Image SHA-256 | `774ebb0fdab64a282dfc73e6168d4a1fb053a51756b71e33f8d516540be1fd32` |
| Overlay disk | 12 GiB qcow2, backing file is the image above |
| Kernel | `6.12.118+deb13-cloud-arm64 #1 SMP Debian 6.12.118-1 (2026-11-20)` |
| Firmware | `edk2-aarch64-code.fd` from QEMU 11.0.1 |
| Machine | `virt`, 4 vCPU, 4 GiB, `-accel hvf` |
| Guest user | `lab`, uid 1001, gid 1001, not root |
| Boot media | NoCloud seed over HTTP at `10.0.2.2:8001` |
| Evidence transfer | The guest uploads files to the host HTTP server |

The guest ran this package set:

| Package | Version |
| --- | --- |
| bubblewrap | 0.12.0-1~deb13u1 |
| clang-19 | 1:19.1.7-3+b1 |
| gcc | 4:14.2.0-1 |
| gcc-14-aarch64-linux-gnu | 14.2.0-19 |
| jq | 1.7.1-6+deb13u4 |
| libc6 | 2.41-12+deb13u5 |
| libc6-dev | 2.41-12+deb13u5 |
| lld-19 | 1:19.1.7-3+b1 |
| llvm-19 | 1:19.1.7-3+b1 |
| musl-dev | 1.2.5-3.1~deb13u1 |

The QEMU command is:

```sh
qemu-system-aarch64 -M virt,gic-version=3 -accel hvf -cpu host -smp 4 -m 4096 \
  -bios edk2-aarch64-code.fd \
  -drive if=virtio,format=qcow2,file=disk.qcow2,cache=writeback \
  -nic user,model=virtio-net-pci -device virtio-rng-pci \
  -serial file:serial.log -monitor none -display none \
  -smbios 'type=1,serial=ds=nocloud;s=http://10.0.2.2:8000/' -no-reboot
```

## Binary

The QEMU target adapter binary at `/tmp/qemu-work/linux-lab/compiler-lab` was built before the current source.
It failed the boundary probe with `Invalid runtime library name: /lib/ld-linux-aarch64.so.1`.
The cause is a merged-`/usr` loader line. The loader lists the interpreter as
`/lib/ld-linux-aarch64.so.1 => /usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1`.
The old parser rejected the left side as a library name.

I built the CLI in the guest at the current working tree and these fixes:

1. `src/native_candidate/linux.rs` and `src/lab/isolated_worker.rs` accept the loader line.
2. `src/dataset/linux_target.rs` emits `.inst` for an AArch64 byte source.
3. `src/lab/isolated_worker.rs` calls `compiler_lab::case::generate_with_profile`.
4. `src/lab/isolated_worker.rs` uses mode 0600 for the policy sentinel.

The final binary is `/home/lab/compiler-lab`.
Its SHA-256 is `4990925fd0c0444db68e6556c283ced323d8992281cc80a19c91190254afe54f`.
The binary is an ELF64 AArch64 little-endian dynamic executable.
It links the guest `libc` 2.41 and runs without a rebuild.

## Controls

The controls ran from the copied repository at `/home/lab/repo`.
The copy holds `check-linux.sh`, `src/native_candidate/fixtures`, and `src/dataset/linux-target-prerequisites.json`.
The host working tree supplied these files. The host SHA-256 values are in `/tmp/debian13-vm/http-root/manifest.json`.

The commands and results are:

| Command | Exit | Result |
| --- | ---: | --- |
| `sh src/native_candidate/check-linux.sh /home/lab/compiler-lab --host-control` | 0 | The host is eligible. |
| `sh src/native_candidate/check-linux.sh /home/lab/compiler-lab --refusals` | 0 | The matrix records the rows below. |
| `sh src/native_candidate/check-linux.sh /home/lab/compiler-lab` | 0 | All six cases meet their expected outcome. |

The full control records these cases:

| Case | Outcome | Evidence |
| --- | --- | --- |
| `correct` | pass | Five comparisons agree. |
| `buffers` | pass | The buffered call agrees. |
| `wrong` | mismatch | One comparison differs. |
| `denied` | malformed_assembly | The detail names the private path. |
| `malformed` | malformed_assembly | The assembly stage is verified. |
| `deadline` | timeout | The execution stage records 3000 ms. |

Each stage of `correct` is `verified` with `cleanup` `verified_init_exit` and a 64-hex `policy_sha256`.
The stages are `linux-policy-probe`, `assembly`, `assembly-inspection`, `runner-build`, and `execution`.
The execution identity matches the report object and byte digests.
The denied private input keeps its sentinel byte.

The refusal matrix with Bubblewrap present records two observed rows:

| Row | Status | Detail |
| --- | --- | --- |
| `denied-private-read` | observed | The detail names the synthetic private path. |
| `malformed-candidate-bytes` | observed | The assembler rejects the mnemonic. |

The other rows stay `not_observed` on this host.
The host supplies Bubblewrap, the target tools, and unprivileged user namespaces.

I moved `/usr/bin/bwrap` to `/usr/bin/bwrap.away` and reran the refusal matrix as `lab`.
The `missing-bubblewrap` row then becomes `observed` with detail `/usr/bin/bwrap`.
The `missing-namespace` row stays `not_observed` because Bubblewrap is absent.
I restored `/usr/bin/bwrap` after the run.
The host policy did not change.

The only `missing-namespace` observation remains the excluded Apple-container guest.
It reports `bwrap: Can't mount proc on /proc: Operation not permitted`.

## Campaign workers

The ignored test `lab::isolated_worker::linux::native_campaign_workers` runs on the bin target.
The command is:

```sh
COMPILER_LAB_NATIVE_TEST_BINARY=/home/lab/compiler-lab \
  target/release/deps/compiler_lab-<hash> \
  lab::isolated_worker::linux::native_campaign_workers --ignored --nocapture
```

The test passes in 6.71 s.
It compares a trusted and an isolated CLIF campaign.
It compares a trusted and an isolated C campaign.
It checks four effective stage policies for each isolated case.
It runs the private descendant control and expects a timeout.
It replays the isolated timeout bundle.

The retained isolated campaigns also pass:

| Lane | Cases | Pass | Stages |
| --- | ---: | ---: | --- |
| CLIF | 1 | 1 | interpreter, none, speed, speed_and_size |
| C | 1 | 1 | compile and execute at O0 and O2 |

The CLIF report has `host_os` `linux` and `host_arch` `aarch64`.
Each stage record has an effective policy object.

I moved `/usr/bin/bwrap` aside again for the absent-sandbox case.
The isolated CLIF campaign returns `unavailable`.
The note is `Locate Linux prerequisite /usr/bin/bwrap: No such file or directory (os error 2)`.
A replay of that failure bundle returns `unavailable` at phase `isolation`.
The replay keeps `requested` `linux` and an empty effective policy.
The replay does not fall back to trusted execution.
A replay after I restored Bubblewrap returns `pass`.

## Admit tests

The library tests `dataset::linux_target` report eight passed and one ignored on the guest.
The ignored test `linux_teacher_round_trips_with_pinned_tools` passes on the guest.
It compiles a native AArch64 program, calls it, and reads the expected result.
It assembles `teacher.s` with `/usr/bin/clang-19`.
It disassembles with `/usr/bin/llvm-objdump-19`.
It reassembles the mnemonic source and matches the full `.text` bytes.

Before the `.inst` fix, the same test failed with status `non-round-tripping`.
The reason was `Unsupported instruction or data at 0x0`.
The cause was a `$d` mapping symbol from the `.byte` directives.
`llvm-objdump` then printed `.word` lines for valid instructions.

The SysV AMD64 half does not run in this guest.
The Linux candidate boundary and the campaign worker compile only for AArch64.
The x86_64 profile has `host_build_matches` false and runtime status `isolation_unavailable`.
A live SysV AMD64 call needs a qualified x86_64 Linux host and an x86_64 boundary.
No such host is available here.

## Eligibility policy

The implemented policy accepts this guest.
`check-linux.sh` accepts Linux, `aarch64`, a non-root user, and equal real and effective IDs.
`Boundary::prepare` accepts a non-root user, the Debian 13 tools, and the declared namespaces.
The code does not inspect the firmware, the hypervisor, or the DMI product name.
The manifest excludes `Apple-container guest receipts` and teacher runs.
It does not exclude QEMU guest receipts.

The admit design says that a guest pass cannot satisfy the isolation gate.
That sentence conflicts with the implemented policy for a QEMU guest.
The recorded guest receipts pass the implemented gate.
A bare-metal host is still required for a native hardware claim.

## Retained receipts

The host retains the receipts under `/tmp/debian13-vm/upload`:

| File | Content |
| --- | --- |
| `evidence4.tar.gz` | Final controls, refusal matrix, and reports |
| `refusals-nobwrap.json` | Refusal matrix with Bubblewrap absent |
| `refusals-nobwrap-evidence.tar.gz` | Full refusal evidence for that run |
| `campaign2-evidence.tar.gz` | Isolated CLIF and C campaigns |
| `nobwrap-evidence.tar.gz` | Absent-sandbox campaign, replay, and restored replay |
| `nobwrap-summary.txt` | Commands and outcomes for that run |
| `final-summary.txt` | Build, controls, roundtrip, and worker test output |
| `roundtrip3.log` | Passing native teacher roundtrip |
| `environment.txt` | Guest kernel, packages, tools, and namespace values |

The guest keeps copies under `/home/lab/evidence`.
The QEMU overlay stays at `/tmp/debian13-vm/disk.qcow2`.

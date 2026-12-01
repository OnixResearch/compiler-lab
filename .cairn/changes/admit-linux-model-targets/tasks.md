# Tasks

## Phase 1: Implementation

- [x] [serial] Define the per-target profiles, versioned identities, and stage status matrix. r[linux_model.matrix]
- [x] [serial] Select target tools explicitly and implement bounded ELF inspection for both architectures. r[linux_model.elf]
- [x] [serial] Version register contracts and add native AAPCS64 and SysV AMD64 runner checks. r[linux_model.abi]
- [x] [serial] Add target-specific mnemonic renderers and ELF section extraction beside the Darwin path. r[linux_model.mnemonic]
- [x] [serial] Enforce the isolation prerequisite before untrusted tool use and execution on each native target. r[linux_model.isolation]

## Phase 2: Verification

- [x] [serial] Check native, guest, missing-host, and teacher-only status rows. r[linux_model.matrix]
- [x] [serial] Check wrong machine, ambiguous symbol, relocation, extra data, and valid non-word-sized x86 text. r[linux_model.elf]
- [x] [serial] Check correct calls, register changes, buffer faults, wrong output words, and replay identity for both ABIs. r[linux_model.abi]
- [x] [serial] Check branch labels, inline data, tool absence, different encodings, and unchanged Darwin output. r[linux_model.mnemonic]
- [x] [serial] Check refusal before tool launch and reject guest receipts as native boundary evidence. r[linux_model.isolation]

## Evidence

The ELF inspection tests now build named fixtures for a wrong machine, an ambiguous entry, a relocation, extra data, and valid non-word-sized x86-64 text.
The tests keep each refusal message apart.
The Darwin path is unchanged.

The target matrix test keeps `guest` null and excludes Apple-container guest receipts and teacher runs.
It holds candidate object admission, isolation, execution, and replay at `not_run`.
The refusal matrix keeps the five refusal rows apart from malformed candidate bytes.

Eight local Linux target tests passed on arm64 macOS. One native tool roundtrip stays ignored.
No eligible bare-metal Linux host supplied a native assembly, execution, replay, or timing result.
The Debian 13 arm64 Apple container guest does not supply the native AAPCS64 boundary.
[attempt.md](../../../src/native_candidate/attempt.md) records the Bubblewrap and `/proc` mount refusals.
The native result stayed absent before the QEMU run.

### QEMU Debian 13 guest

The AArch64 half now passes on a Debian 13.8 aarch64 guest.
The kernel is `6.12.118+deb13-cloud-arm64`.
The binary is `/home/lab/compiler-lab` with SHA-256 `4990925fd0c0444db68e6556c283ced323d8992281cc80a19c91190254afe54f`.
The full native candidate control passes with `correct`, `buffers`, `wrong`, `denied`, `malformed`, and `deadline` cases.
The `correct` run checks AAPCS64 calls, preserved state, and replay identity.
The `buffers` run checks the two pointers and the output words.
The `wrong` run records a mismatch.
The ignored test `dataset::linux_target::tests::linux_teacher_round_trips_with_pinned_tools` passes.
It compiles a native AArch64 program and calls it.
It round-trips the full `.text` bytes through `clang-19` and `llvm-objdump-19`.

The first live roundtrip failed with status `non-round-tripping` and reason `Unsupported instruction or data at 0x0`.
The `.byte` byte source created a `$d` mapping symbol.
`llvm-objdump` then printed `.word` for valid instructions.
The byte source now emits `.inst` directives for AArch64.

The SysV AMD64 half does not run in this guest.
The Linux candidate boundary and worker compile only for AArch64.
The x86_64 profile has `host_build_matches` false and runtime status `isolation_unavailable`.
Exact blocker: a qualified x86_64 Linux host and an x86_64 candidate boundary are absent.
The ABI task stayed open at that point for the live x86_64 call, register, buffer, and replay checks. The x86-64 ABI closure below clears it.

The implemented gate accepts the QEMU guest for the AArch64 runs.
The admit design still says a guest pass cannot satisfy the native isolation gate.
The receipts are `/tmp/debian13-vm/upload/evidence4.tar.gz`, `roundtrip3.log`, and `final-summary.txt`.

### x86-64 ABI attempt

I booted a Debian 13 amd64 guest with QEMU 11.0.1.
The host used the TCG accelerator on macOS arm64.
The guest image is Debian 13.8 genericcloud amd64.
The image SHA-256 is `9f9426098bc304df13ad8e5009529264f99f2ea5a3c9f0fda9759f74d25ee5a0`.
The guest kernel is `6.12.118+deb13-cloud-amd64`.
The guest user is `lab`, uid 1001, gid 1001, not root.
The guest ran bubblewrap 0.12.0, clang-19 19.1.7, llvm-19 19.1.7, lld-19 19.1.7, gcc 14.2.0, and musl-dev.

The binary is `x86_64-unknown-linux-gnu` and dynamically links the guest `libc`.
I cross-built it on macOS with Rust 1.99.0 and an Ubuntu x86-64 sysroot.
The path is `/home/lab/compiler-lab`.
Its SHA-256 is `6cae61babd73f450aed3e935f73dbc53e6dc250cc7a9e288fb87b27bce96a606`.
The test binary is `/home/lab/compiler-lab-tests` with SHA-256 `3fb92546dfc26af305f6550006a36cf248bf3f474294058fe68c25fa75c9ac68`.

I added these x86-64 source paths:

- `src/native_candidate/runner.rs` has a SysV AMD64 wrapper. It checks RSP, RBX, RBP, R12-R15, MXCSR, the x87 control word, and DF.
- `src/native_candidate/linux.rs` selects the x86-64 tools, loader, musl SDK, and runner triple.
- `src/native_candidate/inspect.rs` selects the native ELF machine.
- `src/native_candidate.rs` permits non-word-sized x86-64 text and emits x86-64 metadata.
- `src/native_candidate/linux_gate.c` selects `AUDIT_ARCH_X86_64` and permits `arch_prctl`.
- `src/native_candidate/check-linux.sh` accepts both machines and selects the `linux-x86_64` fixtures.
- `src/native_candidate/fixtures/linux-x86_64/` holds the x86-64 fixtures for calls, register changes, buffer faults, wrong words, and timeout.

The guest results are:

| Command | Exit | Result |
| --- | ---: | --- |
| `sh src/native_candidate/check-linux.sh /home/lab/compiler-lab` | 1 | `toolchain_unavailable` at `runner-build` |
| `/home/lab/compiler-lab-tests dataset::linux_target --test-threads=1` | 0 | 8 passed, 1 ignored |
| The ignored teacher roundtrip test | 101 | mnemonic status `unavailable` |

The policy probe, assembly stage, assembly inspection, and tool identities are `verified`.
The assembly stage admits the x86-64 fixture bytes.
The first failing stage is `runner-build`.
The exact error is `clang-19: error: unable to execute command: Executable "" doesn't exist!.`
The Debian clang-19 driver does not resolve the bound x86-64 linker in the jail.
I bound `/usr/bin/ld` at `/tools/ld` and passed `-B/tools`.
The driver still selects an empty linker path.
The driver rejects `-fuse-ld=lld`, `-fuse-ld=<path>`, and `--ld-path=<path>` in this jail.

The ignored roundtrip test fails because the mnemonic export is `unavailable`.
The assembler arguments include `-target-feature -apxf` and several `-avx512` features.
The reason string is not retained in the evidence. The feature list is the likely cause.

The Phase 2 ABI checkbox stayed open on that block. The x86-64 ABI closure below clears it.
The x86-64 call, register, buffer, wrong-word, and replay checks did not run.
The AArch64 checks were not repeated.

I removed the retained aarch64 QEMU overlay `/tmp/debian13-vm/disk.qcow2` to free host disk space, with Main approval.
The evidence tarballs in `/tmp/debian13-vm/upload` stay.

The x86-64 receipts are `/tmp/amd64-guest/http/evidence-amd64.tar.gz`, `/tmp/amd64-guest/http/run.log`, and `/tmp/amd64-guest/serial.log`.
The guest overlay stays at `/tmp/amd64-guest/disk.qcow2`.

### x86-64 ABI closure

The SysV AMD64 half now passes on the Debian 13.8 amd64 guest.
The kernel is `6.12.118+deb13-cloud-amd64`.
The user is `lab`, uid 1001, gid 1001, not root.
The package `lld-19` was present at version `1:19.1.7-3+b1`.
The file `/usr/bin/ld.lld-19` links to `../lib/llvm-19/bin/ld.lld`.
The version is `Debian LLD 19.1.7 (compatible with GNU linkers)`.
No install command ran.
The path `/usr/bin/ld.lld` is absent, so the gate uses the versioned target path only.

The first failure was a source defect, not a missing linker.
The gate seccomp list omitted `access(2)`.
On x86-64, `access` is syscall 21 and `faccessat` is a different call.
On AArch64, `access` is `faccessat` syscall 48, which the list allows.
The trace shows `access("/tools/clang-19", F_OK) = -1 EPERM`.
Clang then reported an empty executable name.
The tool stage has no `/proc`.
Clang could not read `/proc/self/exe`, so `InstalledDir` was empty.
The `-B/tools` argument selected the BFD linker `/tools/ld`.
That linker needs `libbfd-2.44-system.so`, which the jail does not bind.

I changed three items:
- `src/native_candidate/linux_gate.c` adds the guarded `SYS_access` entry to the tool call list.
- `src/native_candidate/linux.rs` adds `-no-canonical-prefixes` to `runner-build`.
- `src/native_candidate/linux.rs` sets `--ld-path=/tools/ld.lld` for both targets and removes the `/usr/bin/ld` bind.

I cross-built the x86-64 binary on macOS with Rust 1.99.0 and the Ubuntu sysroot.
The build script is `/tmp/local-build.sh`.
The binary is `/home/lab/compiler-lab-new`.
Its SHA-256 is `198adb8b87fad0534da7be5b9e69d27dd0364c0b0b5f7dbe1c2c7a55781bbb31`.

I ran `sh src/native_candidate/check-linux.sh /home/lab/compiler-lab-new` in `/home/lab/repo`.
The command exited 0.
The rows are:
- `correct`: pass, 5 comparisons, agreement.
- `buffers`: pass, 4 comparisons.
- `wrong`: mismatch.
- `abi`: abi_failure, detail "The input [0, 0] returned ABI state 2, and a pass needs 0."
- `buffers-abi`: abi_failure with the same detail.
- `input-write`: crash, exit 139.
- `output-oob`: crash, exit 139.
- `wrong-output`: mismatch.
- `replay`: pass, agreement, and the previous identity.
- `denied`: malformed_assembly, detail names the private path.
- `malformed`: malformed_assembly, no private path.
- `deadline`: timeout, wall 3000 ms.

The stages `linux-policy-probe`, `assembly`, `assembly-inspection`, `runner-build`, and `execution` are `verified`.
Each stage records `cleanup` as `verified_init_exit` and a 64-character policy digest.
The `runner-build` identity holds object `b14fb1472d53430e4333b5fd9b889d40b0a7066b3f9778f40c2a2b06ca38a792` and text `5de1f50d65879323d9e4e5b4173507b02f485723e37b69789ea02238ee598233`.
The `execution` identity adds `runner_sha256` `41d348728b0901e3fccad0e677aea18d868d21f029a60ca3addd55fec62b086e`.
The replay `candidate.o` and `final.bin` are byte-identical to the correct case.
The recorded runner build uses `-no-canonical-prefixes` and `--ld-path=/tools/ld.lld`.

The receipt is `/tmp/amd64-guest/http/evidence-amd64-lld.tar.gz`.
The earlier block receipt `/tmp/amd64-guest/http/evidence-amd64.tar.gz` stays.
The guest overlay stays at `/tmp/amd64-guest/disk.qcow2`.
The AArch64 checks did not repeat.

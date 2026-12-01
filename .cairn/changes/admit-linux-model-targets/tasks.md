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
- [ ] [serial] Check correct calls, register changes, buffer faults, wrong output words, and replay identity for both ABIs. r[linux_model.abi]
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
The ABI task stays open for the live x86_64 call, register, buffer, and replay checks.

The implemented gate accepts the QEMU guest for the AArch64 runs.
The admit design still says a guest pass cannot satisfy the native isolation gate.
The receipts are `/tmp/debian13-vm/upload/evidence4.tar.gz`, `roundtrip3.log`, and `final-summary.txt`.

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
No eligible Linux host supplied a native assembly, execution, replay, or timing result.
The Debian 13 arm64 Apple container guest does not supply the native AAPCS64 boundary.
[attempt.md](../../../src/native_candidate/attempt.md) records the Bubblewrap and `/proc` mount refusals.
The native result stays absent.

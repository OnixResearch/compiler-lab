# Tasks

## Phase 1: Implementation

- [x] [serial] Add three pinned target profiles and verify their closures and ELF metadata. r[qemu_target.pins]
- [x] [serial] Accept a versioned saved case in the existing adapter. Compare both guest runs to the interpreter. r[qemu_target.execute]
- [x] [serial] Add the run-time native-order word and a target-specific expected value to the generated-case protocol. r[qemu_target.endian]

## Phase 2: Verification

- [x] [serial] Resolve each complete profile. Refuse a substituted loader or emulator. r[qemu_target.pins]
- [x] [serial] Execute both roles on all three guests. Check compile-only, common wrong output, absent runner, and timeout controls. r[qemu_target.execute]
- [x] [serial] Check both endian values. Change only the s390x decoder and verify a witness failure. r[qemu_target.endian]

The target adapter passed on all three guests with the retained case and the retained manifests. Compile-only, absent runner, timeout, and endian controls ran. The wrong-output control is in the retained QEMU matrix: expected `16766776186756310186`, observed `16766776186756310187`, outcome `fail_as_designed`. The guests use emulation, so `native_hardware_proof` stays false. See `validation/target_runners/linux-adapter.md`.

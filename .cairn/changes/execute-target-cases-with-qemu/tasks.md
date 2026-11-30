# Tasks

## Phase 1: Implementation

- [x] [serial] Add three pinned target profiles and verify their closures and ELF metadata. r[qemu_target.pins]
- [x] [serial] Accept a versioned saved case in the existing adapter. Compare both guest runs to the interpreter. r[qemu_target.execute]
- [x] [serial] Add the run-time native-order word and a target-specific expected value to the generated-case protocol. r[qemu_target.endian]

## Phase 2: Verification

- [ ] [serial] Resolve each complete profile. Refuse a substituted loader or emulator. r[qemu_target.pins]
- [ ] [serial] Execute both roles on all three guests. Check compile-only, common wrong output, absent runner, and timeout controls. r[qemu_target.execute]
- [ ] [serial] Check both endian values. Change only the s390x decoder and verify a witness failure. r[qemu_target.endian]

QemuContainer ran the three-guest driver matrix under QEMU 8.2.2. The target adapter did not run. The Linux build of HEAD stopped at `cranelift-codegen` under a 1 GiB memory limit. See `validation/target_runners/attempt-linux-adapter.md`.

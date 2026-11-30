# Execute generated target cases with QEMU

## Decisions

Map `aarch64-unknown-linux-gnu` to `qemu-aarch64`, `riscv64gc-unknown-linux-gnu` to `qemu-riscv64`, and `s390x-unknown-linux-gnu` to `qemu-s390x`. Pin each QEMU executable, version, CPU model, cross linker, Rust toolchain, and target library set. Pin the guest loader, libc, and Linux sysroot closure separately from the Rust sysroot. Use immutable package revisions and content hashes. Reject missing or changed inputs before execution.

Use the existing `--mode emulator`, `--target`, `--sysroot`, and `--linker` options. Pass QEMU its pinned guest root with `--runner-arg=-L` and its directory argument. Pass exactly one literal `--runner-arg={binary}`. Verify each ELF machine, byte order, interpreter, and hash before launch. Use the existing bounded session to launch each binary directly under QEMU.

Select a saved scalar case and its exact input rows. Build the reference at O0 and candidate at O2 as the adapter does today. Feed asymmetrical witness bytes `01 23 45 67` to each guest at run time. Have the guest read these as a native-order `u32` without an unaligned pointer cast. Return the decoded integer beside the row outputs. Do not derive the observation from a target name or host byte order.

Keep the legacy output decoder for its fixed probe. For the new driver, retain argv, exit status, stdout, artifact hash, and expected and observed values per role. Check both guest outputs against the case interpreter, not only against each other. Report separate build, execute, decode, and compare stages. Keep `native_hardware_proof` false.

## Rejected Alternatives

A successful cross-link shows that an artifact exists. ELF metadata identifies its intended byte order, not the order observed by guest code. Two toolchains can also agree on a wrong answer.

## Verification

Run the same saved case under all three emulators. Expect `0x01234567` on s390x and `0x67452301` on the other two. Change only the s390x decoder to little endian. The case rows must still agree, but the endian comparison must fail. Repeat one cell in compile-only mode and one without its guest loader.

## Risks and Limits

A missing target library, loader, linker, or emulator leaves the execution cell incomplete. A timeout or a failed guest process supplies no decoded result. Report each separately from a semantic mismatch.

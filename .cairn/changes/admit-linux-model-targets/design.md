# Admit two native Linux candidate targets

## Decisions

Record separate statuses for teacher compilation, mnemonic roundtrip, candidate object admission, isolation, execution, and replay. Each status names the host, guest if present, target, ABI, features, tools, and evidence. A stage without evidence stays unavailable or not run.

| Host and execution environment | Artifact and entry | Current boundary and proposed scope |
| --- | --- | --- |
| AArch64 Darwin, native | Mach-O, `_candidate` | Preserve the current candidate profile and optional Darwin mnemonic fragment. |
| Darwin, Apple-container arm64 Linux guest | ELF, `candidate` | Keep the existing AArch64 guest adapter and image identity. It supplies no native Linux host evidence. |
| Native AArch64 GNU/Linux | ELF64 little-endian, `EM_AARCH64`, `candidate` | Host-native teacher where available. Propose AAPCS64 object, checker, and mnemonic profiles. Native candidate execution stays gated. |
| Native x86-64 GNU/Linux | ELF64 little-endian, `EM_X86_64`, `candidate` | Host-native teacher where available. Propose SysV AMD64 object, checker, and mnemonic profiles. Native candidate execution stays gated. |

1. Bind the actual triples `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu` to distinct target profiles. Do not derive the target from the isolation enum. The [current adapter](../../../src/native_candidate/isolation.rs) starts an arm64 guest with Apple Virtualization. Record the guest image digest separately from the host identity.
2. Select and identify the target assembler, disassembler, runner compiler, linker, and sysroot. Record versions, binary digests, triple, CPU features, dialect, and full arguments. Check the runner binary and host against the selected profile. Tool absence is not malformed candidate code.
3. Inspect relocatable objects without execution. Check ELF class, machine, endianness, executable section, and one defined global function entry at offset zero. Bound the full callable image and any in-image constants. Refuse ambiguous symbols, relocations, external dependencies, separate runtime data, or extra executable sections. Apply AArch64 instruction alignment only to AArch64. Use a complete variable-length decode for the x86-64 mnemonic fragment.
4. Map the admitted bytes at the declared address under the approved boundary. Record the exact bytes, size, address, and digest. Use scalar arguments and optional distinct input and output pointers. Verify guarded buffers, read-only input, zeroed output, return word, and every output word for each call.
5. Specify the argument roles independently of register names. The current buffered specification names X0 through X3 and contributes to semantic identity. Version any revised specification and keep old identities readable. Never label an x86-64 prompt with the AArch64 register contract.
6. For AAPCS64, use X0 and X1 for scalars, X2 and X3 for pointers, and X0 for the return. Check stack state, callee-saved general registers and low D8 through D15, and relevant preserved control state. Use the GNU/Linux platform rules, not the Darwin X18 rule.
7. For SysV AMD64, use RDI and RSI for scalars, RDX and RCX for pointers, and RAX for the return. Check RBX, RBP, R12 through R15, stack restoration and call alignment, direction flag, and preserved floating-point control state. Respect the ABI red zone. Do not apply AArch64 vector or four-byte instruction rules to x86-64. Retain the checker identity and negative controls for each ABI.
8. Keep `teacher.s` and `final.bin` authoritative for the actual host-native teacher target. Disassemble an admitted bounded fragment with pinned tools. Render local targets with the selected assembly dialect and entry convention. Reassemble for the same triple and features. Inspect ELF `.text`, not Mach-O `__text`, and compare its entire admissible extent byte for byte with `final.bin`.
9. Emit `admitted` only on byte equality with valid section, symbol, and relocation checks. Ambiguous branch labels, unsupported instructions, or different encodings do not count as roundtrips. Keep `unavailable`, `non-round-tripping`, and `not_requested` separate. Record the reason without replacing the byte label.
10. Before any untrusted input reaches a native Linux tool or runner, check the separate isolation profile and its qualification for that host. No boundary means `isolation_unavailable`, including on replay. Process limits, a guest pass, and trusted object fixtures cannot satisfy this gate. Replay must match the profile, tools, features, source, and artifact bytes.

## Rejected Alternatives

Changing the architecture enum alone leaves [the AArch64 call wrapper](../../../src/native_candidate/runner.rs) in place. Cross-assembly can check object bytes but cannot certify a native host or its call boundary.

## Verification

Plan one matrix row per target and stage. Use trusted fixtures for exact bytes, symbol bounds, wrong ELF machine, relocations, and changed mnemonics. After isolation qualification, check scalar and buffer results, callee-saved state, and replay on each matching native host. Retain refused rows for missing tools, unavailable hosts, and absent isolation. Keep [the existing Darwin and guest controls](../../../nix/native-candidate-smoke.py) separate.

## Risks and Limits

Variable-length x86 instructions and alternative encodings can change bytes without changing an instruction name. Exact comparison can refuse such a label. A native result covers only the recorded machine, toolchain, ABI fragment, and boundary.

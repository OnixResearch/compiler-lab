# Admit two native Linux candidate targets

## Why

The [teacher](../../../src/engine.rs) compiles for its host. The [mnemonic exporter](../../../src/dataset.rs) accepts only AArch64 Darwin. The [candidate inspector](../../../src/native_candidate/inspect.rs) accepts only AArch64 objects. These are different limits.

## What Changes

Add separate native GNU/Linux profiles for AArch64 and x86-64. Define their ELF artifacts, ABI checkers, tool identities, mnemonic byte oracles, and refusal states. Keep Darwin and Linux guest evidence distinct.

## Impact

Native execution depends on [isolate-linux-native-candidates](../isolate-linux-native-candidates/proposal.md). Keep trusted teacher export separate from candidate execution. A working assembler or disassembler does not authorize an untrusted candidate.

## Out of Scope

No general Linux portability claim, cross-target teacher, emulation result, new proof profile, or measured target result. Other architectures, operating systems, and ABIs stay outside these profiles.

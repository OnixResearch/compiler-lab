# Admit two native Linux candidate targets

## ADDED Requirements

### Requirement: Name the host and each stage
r[linux_model.matrix]

Each target record MUST separate host, guest, artifact target, and stage status. Teacher or guest evidence MUST NOT imply native Linux candidate admission.

#### Scenario: Guest evidence

- GIVEN an Apple-container job produces an AArch64 Linux ELF object.
- WHEN the reporter identifies its execution environment.
- THEN it names the Darwin host and arm64 Linux guest without a native Linux pass.

#### Scenario: Host teacher only

- GIVEN a native x86-64 teacher emits exact bytes but no mnemonic tool is available.
- WHEN the exporter reports the stages.
- THEN the byte label remains usable and the mnemonic status is unavailable.

### Requirement: Admit only the selected ELF profile
r[linux_model.elf]

The inspector MUST check the target toolchain, machine, ELF format, entry, section bounds, and relocations before it admits exact candidate bytes.

#### Scenario: Valid ELF

- GIVEN a self-contained ELF64 image has the matching machine and one bounded entry.
- WHEN the inspector checks its target profile.
- THEN it retains the exact callable bytes and their digest.

#### Scenario: Wrong machine

- GIVEN an x86-64 profile receives an AArch64 ELF object.
- WHEN the inspector checks the header.
- THEN it refuses the object before runner construction.

### Requirement: Observe the correct native call boundary
r[linux_model.abi]

Each Linux execution profile MUST use its own scalar and buffer ABI checker. Replay MUST bind the same checker and artifact.

#### Scenario: Bounded output

- GIVEN a correct SysV AMD64 function writes every declared output word and preserves its caller state.
- WHEN the qualified checker calls the exact bytes.
- THEN it compares the return and every output with the independent evaluator.

#### Scenario: Damaged state

- GIVEN a function returns the expected value but changes a protected register.
- WHEN the target checker closes the call.
- THEN it records ABI failure and withholds admission.

### Requirement: Reassemble the actual host teacher bytes
r[linux_model.mnemonic]

A Linux mnemonic label MUST identify the target tools and reproduce the original finalized bytes exactly. An unsupported view MUST NOT displace the byte label.

#### Scenario: Exact ELF roundtrip

- GIVEN the selected disassembler renders a supported branch with an internal label.
- WHEN the assembler rebuilds the same little-endian ELF text for that triple.
- THEN the exporter admits the mnemonic only after exact-byte and relocation checks.

#### Scenario: Different encoding

- GIVEN the rebuilt instruction has the same printed mnemonic but different bytes.
- WHEN the exporter compares the complete image.
- THEN it reports `non-round-tripping` and retains `teacher.s` and `final.bin`.

### Requirement: Keep native execution behind the Linux isolation gate
r[linux_model.isolation]

Untrusted Linux candidate handling MUST depend on a qualified `isolate-linux-native-candidates` boundary for the selected host. Replay MUST enforce the same gate.

#### Scenario: No qualified boundary

- GIVEN the assembler and checker exist on the matching Linux host but isolation is unavailable.
- WHEN an operator submits an untrusted source or requests replay.
- THEN the system reports `isolation_unavailable` without assembling or executing that source.

#### Scenario: Qualified row

- GIVEN the selected target has matching tools and an independently qualified native boundary.
- WHEN the runner admits a candidate for that row.
- THEN it records the boundary identity and the actual native outcome for that row only.

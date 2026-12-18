# Execute generated target cases with QEMU

## ADDED Requirements

### Requirement: Bind each guest to its tools
r[qemu_target.pins]

Each execution cell MUST bind the full target triple, guest and Rust sysroots, linker, emulator, and exact binary to immutable identities.

#### Scenario: Three target profiles

- GIVEN one complete manifest per target.
- WHEN the adapter resolves the three tool sets.
- THEN each cell records the selected ELF identity, sysroots, QEMU version, hash, CPU, and argv.

#### Scenario: Changed guest root

- GIVEN a different guest loader at the declared path.
- WHEN preflight compares the content identities.
- THEN the cell refuses execution and records the failed pin.

### Requirement: Run both compiled artifacts
r[qemu_target.execute]

A generated-case execution pass MUST include successful reference and candidate guest runs and exact per-row agreement with the case oracle.

#### Scenario: Six guest runs

- GIVEN one saved case with distinct expected rows.
- WHEN the emulator adapter runs both binaries for each target.
- THEN all six process records bind the case, binary, and decoded rows. Each row matches the oracle.

#### Scenario: Compilation alone

- GIVEN the same source and a compile-only request.
- WHEN both binaries link without guest runs.
- THEN the report credits compilation only and leaves execution unproved.

#### Scenario: Common wrong result

- GIVEN two guest binaries that return the same altered row.
- WHEN both guest runs finish normally.
- THEN the oracle comparison fails at that row despite same-target agreement.

### Requirement: Observe native guest byte order
r[qemu_target.endian]

Each guest MUST return a run-time native-order load witness. The adapter MUST check it independently of the case outputs.

#### Scenario: Asymmetric bytes

- GIVEN the guest receives the four witness bytes in order.
- WHEN each guest returns its decoded value.
- THEN s390x returns 0x01234567. The other two return 0x67452301.

#### Scenario: Wrong s390x byte order

- GIVEN the same s390x case with only a little-endian witness decoder.
- WHEN the adapter checks outputs.
- THEN the endian stage fails even though the scalar rows match.

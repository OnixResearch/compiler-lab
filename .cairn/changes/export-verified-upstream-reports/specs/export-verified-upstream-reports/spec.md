# Export a verified standalone upstream issue packet

## ADDED Requirements

### Requirement: Export a standalone predicate
r[upstream_packet.standalone]

Each supported language and predicate pair MUST provide runnable standalone source, inputs, tool versions, flags and exact expected and observed behavior. Unsupported pairs MUST remain explicit.

#### Scenario: C-family comparison

- GIVEN a supported C or C++ reduction has a verified reference and a retained wrong result.
- WHEN the adapter prepares the packet.
- THEN it reuses the exported source and compile and run commands for both sides.

#### Scenario: Rust and CLIF adapters

- GIVEN a Rust ICE needs an exact marker or a CLIF mismatch needs a complete input and output vector.
- WHEN the adapter exports the selected predicate.
- THEN the packet names the tool and preserves that predicate without a compiler-lab workspace.

#### Scenario: Unsupported contract

- GIVEN a CLIF observation depends on internal checker state with no standalone driver.
- WHEN the adapter examines the case.
- THEN it reports unsupported without a substitute predicate.

### Requirement: Verify the exported bytes before credit
r[upstream_packet.rerun]

A packet MUST report reproduced only after fresh original and standalone checks match the exact selected predicate. No-credit outcomes MUST keep the reason and evidence.

#### Scenario: Fresh verification

- GIVEN the original and clean standalone builds both reproduce the selected diagnostic with the recorded arguments.
- WHEN the verifier closes the packet.
- THEN it records both runs, tool identities and the reproduced status.

#### Scenario: Unrelated failure

- GIVEN a stale executable could reproduce the value but the fresh build fails for another reason.
- WHEN the verifier checks the packet.
- THEN it records the new error and gives no reproduction credit.

#### Scenario: Deliberate control

- GIVEN an intentional fault reproduces exactly.
- WHEN the verifier classifies the result.
- THEN it records a reproduced control without upstream defect credit.

### Requirement: Review before sharing
r[upstream_packet.review]

A ready-to-file issue body MUST describe only verified shareable evidence and retain review status. A Compiler Explorer link MUST be optional and opt-in. The exporter MUST NOT upload any artifact.

#### Scenario: Reviewed draft

- GIVEN a reviewer approves the standalone bytes and draft after a fresh reproduction.
- WHEN the operator requests the local packet.
- THEN it contains ready-to-file text with exact commands, expected and observed behavior, versions and limitations.

#### Scenario: No consent

- GIVEN an unreviewed packet includes private paths and source.
- WHEN the user requests default output.
- THEN the local draft stays unapproved with no Compiler Explorer URL, network request or upstream issue.

#### Scenario: Explicit link

- GIVEN a reviewer approves public source and flags for a supported Compiler Explorer configuration.
- WHEN the user opts in to a link.
- THEN the exporter builds a local link from only those approved fields without contacting the service.

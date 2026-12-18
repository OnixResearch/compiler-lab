# Generate cases with real C ABI calls

## ADDED Requirements

### Requirement: Bounded replayable graphs
r[callgen.graph]

The generator MUST save and validate the complete typed graph before emission. Replay MUST use the saved graph and inputs without a random choice.

#### Scenario: Shared callee

- GIVEN A fixed seed describes a diamond with a shared leaf.
- WHEN The interpreter runs the saved graph twice.
- THEN Both runs visit the same ordered edges and produce identical result fields.

#### Scenario: Cycle or type error

- GIVEN An edge targets an earlier node or supplies eight words to a nine-word declaration.
- WHEN Validation reads the case.
- THEN It names the invalid edge and refuses execution.

### Requirement: Real call boundaries
r[callgen.boundary]

The lane MUST check every declared signature in both ABI Cafe directions. It MUST bind required graph calls to separate linked objects in each language assignment.

#### Scenario: Mixed argument and return paths

- GIVEN The manifest includes all six arities, Pair and Triple returns, and a Pair argument.
- WHEN The two graph builds and signature checks finish.
- THEN The linked code identifies each designated edge. Each signature receives an explicit result in both directions.

#### Scenario: Missing edge or result

- GIVEN A build lacks a required call or the report omits one function result.
- WHEN The checker reads the artifacts.
- THEN It marks the evidence incomplete even if the summary claims success.

### Requirement: Live values and preserved registers
r[callgen.preservation]

The pressure case MUST check values live across a non-tail call and all ten declared register tags. It MUST record the optimized register evidence.

#### Scenario: Preserved state

- GIVEN A pressure entry keeps a live word in a preserved register across its nested call.
- WHEN The wrapper invokes the entry.
- THEN All ten tags and the ordered live-value result match.

#### Scenario: Register control

- GIVEN An isolated assembly control clears x19 before return with the correct numeric result.
- WHEN The same wrapper calls that control directly.
- THEN It records the x19 mismatch and restores the original caller state.

### Requirement: Independent results and controls
r[callgen.observation]

The lane MUST compare every root result field per input in both builds against the interpreter. It MUST retain the inputs, expected and actual fields, and replay identities.

#### Scenario: Complete replay

- GIVEN The case, manifests, source, objects, commands, binary, tool identities, and hashes match the receipt.
- WHEN Replay executes the retained inputs.
- THEN It reproduces each result and register observation by build and input.

#### Scenario: Position controls

- GIVEN One control swaps arguments eight and nine. Another swaps the first two returned Triple fields with matching types.
- WHEN Each altered body runs separately with unequal position tags against unchanged expectations.
- THEN Each yields a value mismatch for its fixed witness. Neither counts as a compiler defect.

#### Scenario: Stale evidence

- GIVEN A retained object digest differs or a build never runs.
- WHEN The checker admits the receipt.
- THEN It refuses a pass without reporting an ABI value disagreement.

# Generate cases with real C ABI calls

## Decisions

### Case and interpreter

Use a separate versioned case document. Save seed, generator version, target, entry, typed node table, ordered call sites, argument expressions, result expressions, and ordered input rows. Use 2–8 reachable nodes. Allow at most two calls per body, depth four in edges, 32 scalar operations per body, and 128 input rows.

Use a larger node index at each edge. Resolve every argument and field use before emission. Reject unused nodes and wrong arities. This bounds execution to 31 node visits per root invocation.

Use fixed-width unsigned words. Use the [scalar integer semantics](../../../src/integer.rs) for addition, XOR, and masked rotation. Use the existing C operation helpers inside bodies, not as evidence for graph edges.

Each call consumes runtime operands or declared constants. Bind its result once before any later use. Keep call order explicit. Interpret the graph from its document, not from emitted source or ABI Cafe observations.

### Forced coverage

Generate distinct shapes from the seed. Include a chain and a diamond with a shared leaf in the fixed replay corpus. Freeze a manifest of coverage shapes before execution. Use arities 0, 1, 7, 8, 9, and 12 across that corpus.

Include an 8-word call and a 9-word call on the same path.

Return a `Pair` of two words and a `Triple` of three words by value. Make a caller consume each field in order. Include a by-value `Pair` argument. Check C size, alignment, and field offsets against Rust `repr(C)` before admission.

### Two complementary builds

Generate KDL from the frozen signatures. Run the pinned ABI Cafe harness for each function in both directions as in the [lane guide](../../../docs/validation.md#abi-cafe-c-abi-profile). ABI Cafe checks argument and result transport, not graph semantics.

For graph execution, alternate C and Rust nodes by graph level in the fixed corpus. Use opposite languages at designated boundaries. Reverse the language assignment for the second build.

Use matching external prototypes, `extern "C"` definitions, and separate compilation for every node. Disable LTO and cross-unit IR import.

Retain each object and the linked executable. Use object relocations and linked disassembly to bind each designated call site to its target. Use a returning call, not a tail branch, on pressure paths.

### Preserved state

Derive at least twelve independent live words from runtime input in a pressure caller. Use them after an opaque call in an order-sensitive result. Inspect the optimized pressure site for a live value in a preserved register across the call. Record spills separately. Do not count source locals as register evidence.

Use a Darwin arm64 assembly wrapper around a pressure entry. Save the wrapper's own nonvolatile state, install distinct tags in x19–x28, call the entry, compare tags, and restore state before return.

Keep SP aligned and do not use x18. Name only the tested registers in the receipt. Compare the scalar or record result independently of the tag comparison.

## Rejected Alternatives

A no-inline annotation alone does not prove that the linked binary contains the declared edge. Two compilers can agree on the same wrong value. A sum cannot detect reversed arguments.

## Verification

Use distinct position tags and an ordered rotate/XOR fold. Freeze one input with unequal eighth and ninth words and another with unequal record fields. Run the original, the control, and the original again from retained bytes. Use separate controls for value transport and preservation. Refuse missing edges even if all return values match.

## Risks and Limits

The target is `aarch64-apple-darwin`. Register and indirect-return classifications do not transfer to other targets. Report a missing tool or unsupported host separately from a value mismatch. A compiler can spill every live value. Such a build cannot establish the preserved-register pressure requirement.

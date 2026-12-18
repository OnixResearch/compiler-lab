# Check Octet compiler facts across rustc revisions

## Decisions

Start with the [MIR extraction fixture](../../../docs/validation.md#mir-extraction). Check the direct call from `run` to `inner::helper` and the distinct `wrap::<u32>` instance. Identify each expectation by module path, definition or instance, type arguments, and fact kind. Record source spans where both formats support them. Do not use numeric compiler IDs or bare display names as shared keys.

Pin the source, features, target, dependencies, and requested inventory. Each producer records its own rustc, sysroot, collector, and MIR phase. Keep raw records and a versioned mapping beside each normalized result. Compare compatible facts across pins without importing them as facts from the same session.

Run a matching baseline before the candidate. Compare each record with the independent fixture expectations before comparing revisions. Sort differences by stable fact key. Preserve unsupported, opaque, missing, and observed states. A missing item from the expected inventory prevents qualification.

## Rejected Alternatives

A raw digest difference can reflect a compiler identity change. Raw digest equality also cannot detect an omission in both collectors. Compare required facts rather than complete file equality.

## Verification

Exercise the call and generic instance on genuine pinned tools. Remove the required call from a copy of a complete record. Change the MIR phase and omit a required shard in separate controls.

## Risks and Limits

The lab extractor and Octet support different host and compiler combinations. If the required target or collector cannot run, report that cell as unavailable. Do not substitute the baseline executable.

# Export a verified standalone upstream issue packet

## Decisions

Use the existing C-family `export/case.c` or `export/case.cpp`, `reproduce.sh` and `reproduction.json`. Use the Rust regression predicate, standalone source, commands and report rather than a second Rust oracle. For CLIF, admit a `.clif` file only with a named standalone runner, inputs and an independent expected result or exact diagnostic. Reject formats that cannot express the predicate.

Record source and input digests, tool identities and versions, target, build flags, ordered argument vectors, phase and reference contract. Use exact expected and observed words or the complete diagnostic predicate and process outcome. Rebuild from exported inputs in a clean directory. Do not execute stale binaries or count an unrelated error.

Prepare a local issue draft with steps, expected result, observed result, tested versions, flags and verification status. Review the exact shareable files and text under the [disclosure policy](../../../docs/results.md#share-evidence). If a redaction changes a reproducer, recheck those bytes before approval.

## Rejected Alternatives

Do not count a copied bundle, a Godbolt link or a pre-existing failure report as an independent rerun.

## Verification

Run each admitted format without the original work tree. Compare the fresh witness with the original predicate. Exercise deliberate controls and a corrected program.

## Risks and Limits

Reproduction is evidence for one input and configuration. Unsupported drivers, private source and unstable observations can prevent a ready-to-file packet.

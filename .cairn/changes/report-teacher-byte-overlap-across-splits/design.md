# Report identical teacher bytes across dataset splits

## Decisions

Use only successful teacher records. Bind the compiler and lab executable identities, target, calling convention, optimization level, flags, and target features. Compare the actual retained `final.bin` with its recorded digest. Do not trust a missing artifact or a stale hash.

Index training records by configuration, length, and SHA-256. For a candidate match, confirm byte equality. Record matching training record identities in a stable order. An evaluation record is unseen only when its configuration has a complete comparable training group and no match. With no comparable group or incomplete evidence, report an unknown result instead of novelty.

Report per-record results and counts for seen, unseen, and unknown records. Preserve the original structural identities, memberships, and split rule. Do not read the private evaluator input files.

## Rejected Alternatives

Removing duplicates would change the meaning of the existing split. Comparing assembly text or source names does not answer whether the final machine bytes match.

## Verification

Use a controlled arm64 export with modulus 5 and speed optimization. The one-step schema 2 cases use constant operands. Include `rotate_left(x, 0)` and `x + 0`. Compare their saved bytes and verify that the report keeps their distinct structural groups.

## Risks and Limits

Identical code bytes in a comparable build do not prove equivalent source semantics for every context. Different bytes can also implement the same function.

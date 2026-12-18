# Generate defined pointer alias cases

## Decisions

### Saved geometry

Store the seed, generator version, ordered inputs, initial bytes, two `(base, length)` views, and ordered instructions. Use one array of 8–64 bytes, including one guard byte at each end. Both views lie in the interior. Use 1–32 instructions and 1–128 input rows. Save the entire case for replay without regeneration.

Express addresses as indices relative to the same array. Use checked arithmetic for every endpoint, including host integer conversions. Reject empty views and zero-width operations. For each load or store, check `offset <= length` and `width <= length - offset` before pointer creation. Width is 1, 2, 4, or 8 bytes.

### Generator and semantics

Vary bases, widths, order, and values by seed. Keep fixed cases for identical, disjoint, adjacent, contained, and partially overlapping views in both directions. Classify half-open intervals from their endpoints. Count a partial-overlap witness only if the intervals intersect and neither contains the other. The fixed corpus includes a store and a later load whose byte ranges intersect strictly in part.

Start an unsigned 64-bit accumulator from the input word. Load replaces it with the little-endian value. Store writes its low bytes, least significant first. An XOR instruction combines the accumulator with a literal between accesses. Return the accumulator. Every instruction completes before the next instruction reads memory.

Emit a kernel with two ordinary `unsigned char *` parameters in C or two `*mut u8` parameters in Rust. Compile the kernel separately from the driver without LTO. Derive both pointers by addition from the same live base. Use byte accesses for every width, even at a word-aligned offset. Admit only targets with eight-bit bytes and an exact 64-bit unsigned type.

In C, widen each byte to `uint64_t` before a left shift. Use shifts from 0 through 56. Do not use `restrict`, type punning, or overlapping `memcpy`. In Rust, derive both views from one raw base pointer. Do not form overlapping references or slices. Do not access the owning array through a reference until the kernel returns.

### Independent memory oracle

Give the interpreter one fresh byte vector for each input. Use integer indexing and standard little-endian byte conversion, not emitter expressions or separate view copies. Reset each executable to the same complete initial image for every invocation. Include guards, gaps, and bytes outside the last store in the observed array. Compare the scalar and each byte in address order. Do not accept a checksum, a changed-byte list, or a match between compilers instead.

Keep the validated case, source and binary hashes, compiler identities, flags, target, input order, expected bytes, and actual bytes. Report the first unequal offset and its expected and actual bytes. A short, missing, extra, or duplicate observation is incomplete. Report a failed build or unavailable compiler separately from a value mismatch.

## Rejected Alternatives

Two slices from `split_at_mut` cannot represent a partial overlap. Two private copies remove the read-after-write dependency. Casting an odd byte address to a word pointer does not establish alignment.

## Verification

Use an array of 16 bytes with initial byte `i` at index `i`. Let A cover `[2,10)` and B cover `[5,13)`. Store `0x44332211` through A at offset 1. Load four bytes through B at offset 0. Expect `0x08074433`, not the initial `0x08070605`.

Change one candidate to read B before the store and return that stale value. Its final memory still matches. Change another candidate driver to flip byte 15 after the kernel returns. Its scalar still matches. Both controls remain in the allocation and use defined operations. Restore the originals and check both observations again.

## Risks and Limits

This profile tests byte-aligned accesses only. It makes no claim about typed word pointers or other provenance models. Sanitizer or Miri runs can detect emitter mistakes. A clean run does not replace bounds checks or the language restrictions.

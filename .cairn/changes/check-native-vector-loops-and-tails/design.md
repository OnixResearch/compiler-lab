# Check native vector loops and their tails

## Decisions

Freeze a schema 1 case with three mixed-operand steps: XOR with immediate `17`, add with `31`, then XOR with `0x8000000000000001`. Use the 116 ordered input pairs from the scalar seed 17, size 3 fixture. Retain the case bytes and model output words.

Emit a separate batch entry. Let the compiler inline the scalar body only in this profile. The loop reads two distinct input arrays and writes one distinct output array. Set the length at runtime. Do not place I/O in the loop.

Compare ordinary `-O3` with `-O3 -fno-vectorize -fno-slp-vectorize` on the same target. Retain the source, tool identity, flags, binary digest, and [optimization record](https://llvm.org/docs/Vectorizers.html#diagnostics) from each build. Match the successful remark to the batch function and loop, not to another loop. Record the reported vector width and interleave count.

Check every prefix length from zero through the full row count. Compare each written word with the model. Check the guard words and the untouched output suffix after each call.

## Rejected Alternatives

A checksum can hide a wrong tail element. A compiler flag requests an optimization but does not show that the compiler applied it to this loop.

## Verification

The local arm64 probe reported vector width 2 and interleave count 4. Both builds matched the model at every prefix length. Only the vector build had a vectorization record for the batch loop. These factors are observations, not portable thresholds.

## Risks and Limits

A legal target can decline vectorization. Report its semantic result separately from the absent vectorization evidence. Untouched guard words are a bounded observation, not a memory safety proof.

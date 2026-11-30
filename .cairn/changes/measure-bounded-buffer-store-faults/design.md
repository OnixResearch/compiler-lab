# Measure omitted stores in bounded-buffer cases

## Decisions

Use the same case, input rows, input buffer, and observation rule for the reference and mutant. Reset the output buffer to zero before every call. Follow the [model store rule](../../../src/evaluator.rs#L303-L324). At one site, omit only the memory write. Keep the accumulator and its normal checksum update.

Count one mutant per static store site, not one per input row. Compare the complete observation on each row. For a detected mutant, retain a first differing row, output index, expected word, and observed word. A case without stores contributes no mutant.

Classify an undetected omission as overwritten only if a later unconditional store writes the same fixed index. Otherwise report that the saved inputs did not distinguish it. Never infer equivalence on all inputs. Publish raw counts and keep this metric separate from scalar mutation rates.

## Rejected Alternatives

Deleting the entire instruction can change a checksum even when the write has no visible effect. Comparing only the scalar return misses errors in the distinct output buffer.

## Verification

Freeze the seed range and generator version from the probe. At seed 2, steps 5 and 11 write word 0 before step 25 writes it again. Only omission of the final write changed the saved outputs. Include a zero-length output buffer and a final store that writes the initial value.

## Risks and Limits

The overwrite classification relies on unconditional stores to fixed indices and distinct input and output buffers. Do not reuse it for a different memory model.

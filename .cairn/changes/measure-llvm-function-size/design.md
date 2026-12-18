# Measure LLVM function bytes apart from object size

## Decisions

Bind the measured object digest, target, compiler and code generator settings, pipeline, and entry name. Keep the current file-size field and units. Report executable section size and function size under distinct names.

Find one defined function symbol for the entry. Use its section, offset, and nonzero symbol size. Check that its complete extent lies in the section before hashing those bytes. Do not use the size of a whole section or the distance to the next symbol as a substitute.

Compare the same entry across pipelines under the same target and code generation settings. Keep file extent, section extent, and symbol extent distinct. Record unresolved relocations in the function range. Equal relocatable bytes alone do not establish equal linked behavior. Missing or ambiguous symbols give no function-size comparison.

## Rejected Alternatives

A stripped file or a section-total measurement can still include padding and other functions. The smaller O2 objects also omit `.eh_frame`. That omission does not shorten the measured instructions.

## Verification

Measurements from the saved x86-64 objects:

| Pipeline | Object bytes per fixture | `add` function bytes | `mul` function bytes |
| --- | ---: | ---: | ---: |
| Identity, mem2reg with instcombine, simplifycfg with instcombine | 760 | 5 | 8 |
| Default O2 | 520 | 5 | 8 |

Within each fixture, all four function digests matched. Check a non-code section change and a function whose bytes change without a size change.

## Risks and Limits

A symbol does not include every literal pool, referenced function, or linked cost. Report the measured extent, not an estimate of total workload size.

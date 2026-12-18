# Generate floating-point cases

## Decisions

### Case and execution boundary

One versioned case holds one operation and 1 through 128 independent runtime operand tuples. Size selects the tuple count. Reject sizes outside that range. Encode words as exactly eight or sixteen lowercase hex digits.

Record the generator version and seed. Mix a fixed-order boundary corpus with seeded raw patterns. Include both zero signs, subnormal boundaries, minimum normals, adjacent values, halfway ties, overflow, infinities and varied NaNs.

Start with one `i32, i32 -> i32` Wasm export. Reinterpret its runtime arguments, execute one `f32.add`, then reinterpret the result as an integer. Use no memory, loops, imports or decimal float conversions. Start exact scoring with non-NaN operands and non-NaN sums. Record exclusions.

Enable NaN arithmetic only under the set policy below. Add equivalent `i64` transport and `f64.add` in a separate profile. Use `1 + 2^-52` to detect a binary32 detour. Validate the module and execute bounded calls on each selected engine.

### Reference and NaN membership

Extend the [SoftFloat 3e recipe](../../../validation/wasm_f32_add/oracle.py) beyond `f32_add`. Bind the archive digest, 8086-SSE specialization, source and driver digests, compiler, flags and executable digest. Call `f32_add` or `f64_add` on raw words. Reset state per tuple. Use near-even rounding and tininess after rounding.

Do not score exception flags. Disable flush-to-zero and denormals-as-zero on candidate paths. Report an unsupported mode separately. Compare every bit of a non-NaN result, including zero and infinity signs.

Apply the [Wasm numeric rules](https://www.w3.org/TR/wasm-core/#numerics) to arithmetic NaNs. If all NaN inputs are canonical, allow only canonical NaNs of either sign. This includes invalid operations without NaN inputs. Otherwise allow arithmetic NaNs of either sign.

Test for an all-ones exponent and a set top fraction bit. For the canonical set, also test that all other fraction bits are zero. Use 23 fraction bits for binary32 and 52 for binary64. Do not quiet signaling operands before classification. Retain the SoftFloat word as a diagnostic, not the sole allowed NaN word.

A separate reinterpretation round trip preserves every bit, even a signaling payload and its sign. It is not arithmetic. Store the predicate ID, masks, input words, reference word and actual word. Never normalize actual words before comparison. Reject unknown contracts before scoring.

### Fusion policies

Use three runtime operands of the same width. For `split`, call SoftFloat multiply, store its width-specific result, then call add. Use Wasm `mul` then `add` without relaxed operations. For `fused`, use `f32_mulAdd` or `f64_mulAdd` for one final rounding.

Use a strict native candidate with explicit `fmaf` or `fma`, verified format, round mode and bit transport. Use no fast-math flags. Record the compiler, linked math library and floating-point environment. Exclude NaN operands and NaN-producing native rows without a native payload contract. Do not accept either answer for a strict policy.

At binary32 use u = 2^-23. At binary64 use u = 2^-52. In each case compute (1 + u) times (1 - u) plus -1. The separate multiply rounds to one. The fused result is exactly -u². This checks the operation, not a particular hardware instruction.

### Replay and reduction

Follow the original and final bundle pattern in [reduce.rs](../../../src/reduce.rs). Persist case bytes, module or native artifact, build commands, engine and target identities, policies and per-row observations. Replay saved bytes with identical settings. Recompute membership rather than demand identical legal NaN bits. Report stale inputs and tool drift separately.

Remove tuples first. Then simplify operand bits in a fixed order. Keep the same operation, result predicate and defect class on repeated execution. Do not accept skips, crashes or different fusion policies as smaller examples.

## Rejected Alternatives

Host arithmetic can share a compiler defect with the candidate. Tolerance comparison loses the sign of zero. One canonical replacement for all NaNs hides invalid results. One reference for both fusion policies rejects a correct result.

## Verification

Check each width and policy separately with the specified hand-calculated vectors and labeled controls. Report generated, excluded, executed, matched and mismatched counts by profile.

## Risks and Limits

Engine agreement is not an oracle. Missing tools, timeouts, truncated output and reference failures cannot produce numeric verdicts. A finite corpus cannot prove compiler correctness.

# Check Wasm f32.add result bits against SoftFloat

## Decisions

Pin SoftFloat Release 3e, its source digest, specialization, build flags, and executable identity. Set round-to-nearest with ties to even. Pass operand words to `f32_add` as binary32 encodings. Do not convert through decimal or use host floating-point addition as the oracle.

Freeze a single Wasm module with an `(i32, i32) -> i32` export. Reinterpret each argument as `f32`, execute `f32.add`, and reinterpret the result as `i32`. This keeps the operation on runtime inputs and preserves zero signs. Bind the module digest, export, ordered input words, engine identities, and oracle settings.

Follow the [Wasm numeric contract](https://webassembly.github.io/spec/core/exec/numerics.html#op-fadd). Exclude NaN operands and opposite infinities, whose sum is NaN. Accept infinity from finite overflow. Compare the complete 32-bit encoding with no tolerance. A missing engine or oracle gives no agreement verdict.

Hand-checked controls use these binary32 encodings:

| Case | Left | Right | Expected |
| --- | --- | --- | --- |
| Negative zero | `80000000` | `80000000` | `80000000` |
| Halfway, even lower neighbor | `3f800000` | `33800000` | `3f800000` |
| Halfway, even upper neighbor | `3f800001` | `33800000` | `3f800002` |
| Two least positive subnormals | `00000001` | `00000001` | `00000002` |
| Finite overflow | `7f7fffff` | `7f7fffff` | `7f800000` |

## Rejected Alternatives

A tolerance check would hide a one-bit rounding error and could treat both zero signs as equal. Constant operands would test constant folding instead of the runtime operation.

## Verification

Run the hand-checked vectors through SoftFloat and each selected engine. A labeled control that flushes a subnormal result to zero must fail. A second control that clears the negative-zero sign must also fail. Reject NaN cases before scoring. Replay the exact module and input words.

## Risks and Limits

The [Wasm corpus](../../../validation/wasm_fuzz/receipt.json) and the new profile have different observation rules. A finite comparison with SoftFloat does not prove all-input floating-point correctness.

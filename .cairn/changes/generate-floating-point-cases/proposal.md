# Generate floating-point cases

## Why

The [case language](../../../docs/architecture.md#case-language) uses integer words. The [Wasm addition pilot](../../../docs/validation.md#wasm-binary32-addition) checks one binary32 operation on fixed inputs. It excludes NaN operands and opposite infinities. Differences in NaN payloads or in the number of roundings do not always show a defect.

## What Changes

Add an opt-in generator with binary32 and binary64 operands. Start with bounded Wasm `f32.add`. Add separate binary64, fused and split profiles. Use SoftFloat for arithmetic and the opcode contract for the allowed result set. Save seeds and exact artifacts for replay and reduction.

## Impact

Add a separate case type beside [the scalar profiles](../../../src/case.rs). Use the recipe pattern in [oracle.py](../../../validation/wasm_f32_add/oracle.py). Keep schema 1 and 2 replay unchanged.

## Out of Scope

No fast math, tolerance comparisons, decimal interchange, exception-flag verdicts or claim about all IEEE 754 operations. Do not change the pilot vectors, module or receipts.

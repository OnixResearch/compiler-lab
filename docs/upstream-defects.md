# Upstream defects

[Project overview](../README.md) · [Documentation](index.md) · [Validation](validation.md)

This page records each defect in another tool that this project found.
A defect enters the record only with a reduced reproducer, an issue link, and a status.
The [fixtures](../tests/fixtures/upstream-defects/) hold the reproducers.

## Soufflé 2.5 drops a valid unsigned row

The constant simplifier removes a rule whose two zero literals have the same inferred type.

| Field | Value |
| --- | --- |
| Reported | [souffle-lang/souffle#2601](https://github.com/souffle-lang/souffle/issues/2601) |
| Fix proposed | [souffle-lang/souffle#2602](https://github.com/souffle-lang/souffle/pull/2602) |
| Status | Reported, fix proposed, no review yet |
| Affected | Soufflé 2.5, built with `SOUFFLE_DOMAIN_64BIT=ON` |
| Found by | The Datalog lane boundary corpus |
| Reproducer | [`souffle-2601.dl`](../tests/fixtures/upstream-defects/souffle-2601.dl) |

Run the reproducer against the pinned build:

```sh
souffle -D - tests/fixtures/upstream-defects/souffle-2601.dl
```

The expected row is `1`, as recorded in [`souffle-2601.expected.csv`](../tests/fixtures/upstream-defects/souffle-2601.expected.csv).
The release build prints no row.
The compiled mode shows the same result with `souffle -c -D -`.

### Cause

`SimplifyConstantBinaryConstraintsTransformer` compares the two literals as AST nodes.
`NumericConstant::equal` also compares the explicit type annotation.
Thus `0u` and `0` differ as nodes, although the type analysis gives both the type `unsigned`.
The simplifier replaces the constraint with `false`, and the next pass removes the rule.

### Effect on this project

The Datalog emitter writes the `u` suffix on every constant operand and guard literal.
The lane therefore does not depend on the defect.
The suffix stays until the project pins a fixed Soufflé release.

### Proposed fix

[PR #2602](https://github.com/souffle-lang/souffle/pull/2602) compares the two values at the inferred type.
It uses the same literal conversions as the RAM translator.
Structural AST equality stays unchanged.
The pull request adds equality and inequality cases with explicit and inferred literals.

## Defects reproduced as controls

These public reports serve as controls for the C and Rust lanes.
This project did not find them.

| Defect | Affected | Fixed | Control |
| --- | --- | --- | --- |
| [LLVM #124387](https://github.com/llvm/llvm-project/issues/124387) | Clang 19.1.7 | Clang 20.1.8 | [`nix/known-clang-control.py`](../nix/known-clang-control.py) |

The control keeps one fixed witness and one generated family.
Each generated case selects one bit from two runtime inputs.
A `noinline` entry calls a helper that Clang can inline.
The fix clears a `range` attribute that no longer holds after the operand changes.

### Coverage in the generated lanes

The C and C++ emitters call one helper per operation for case schema 2.
Each call crosses a function boundary that the optimizer inlines.
This shape closes the function-boundary gap.
Before this change, both lanes kept every operation inside one function.
The shape does not make the lanes detect this defect.
The generated arithmetic uses wrapping `uint64_t` values, and the affected optimizer needs a stale signed range fact.
Fifty generated cases at size 24 showed no mismatch on Clang 19.1.7.
The control family keeps the detection claim.

## Deliberate faults

[`nix/planted-bugs.json`](../nix/planted-bugs.json) holds two injected Cranelift rules.
Those entries show that a campaign detects a wrong result.
These rules do not report an upstream defect, and they do not enter this record.

## Add a defect

1. Reduce the failure to the smallest input that keeps the wrong result.
2. Put the reproducer under `tests/fixtures/upstream-defects/` and record the expected output.
3. Add a section with the affected and fixed versions, the issue link, and the status.
4. Report the defect upstream with the reduced case.

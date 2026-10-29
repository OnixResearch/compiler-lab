# CLI options and execution contracts

[Documentation index](index.md) · [Setup](getting-started.md) · [Compiler workflows](workflows.md)

Use this reference for public workflow commands.
Run examples from the repository root in the project shell after `cargo build --locked`.
For adapter-specific options, use the topic guide and the selected command's `--help` output.

## Contents

- [Inspect command help](#inspect-command-help).
- [Output paths](#output-paths).
- [Campaign options](#campaign-options).
- [Optional Rust candidates](#optional-rust-candidates).
- [Timeouts and storage](#timeouts-and-storage).
- [Nested validation commands](#nested-validation-commands).
- [Replay configuration](#replay-configuration).
- [Machine-readable evidence](#machine-readable-evidence).

## Inspect command help

The executable's `--help` output lists its accepted options.
This reference describes current defaults, not a cross-version compatibility promise.
Inspect each command level separately:

```sh
./target/debug/compiler-lab --version
./target/debug/compiler-lab run --help
./target/debug/compiler-lab validate source-fuzz --help
./target/debug/compiler-lab validate source-fuzz campaign --help
```

## Output paths

`--out` names an output directory, not a JSON file.
The CLI creates the directory and rejects an existing target.
A parent directory can already exist.

| Commands | `--out` requirement |
| --- | --- |
| `generate`, `coverage`, `benchmark`, `validate` checks | Supply a new output path |
| `run`, `guided`, `replay`, `reduce`, `self-test` | Optional. Omission creates a unique directory under `runs/` |

Use a unique parent from `mktemp -d`, then give each command a new child path.
The [setup tutorial](getting-started.md#run-a-first-comparison) shows this pattern.
Preserve an existing evidence directory instead of reusing it for a new execution.

## Campaign options

This table applies to `run`.
Other commands can use the same option names with different defaults.

| Option | Default | Accepted values or meaning |
| --- | --- | --- |
| `--cases` | `32` | `1` through `100000` generated cases |
| `--seed` | `1` | Unsigned 64-bit decimal integer, `0` through `18446744073709551615` |
| `--size` | `24` | `3` through `256` generated instructions |
| `--lane` | `clif` | `clif`, `rust`, `c`, `swift`, `kotlin`, `both`, `wasm`, or `all`. |
| `--toolchain` | `1.99.0` | Rust toolchain for the Rust lane |
| `--c-compiler` | `cc` | C compiler program name or path |
| `--swift-compiler` | `swiftc` | Swift compiler program name or path. |
| `--kotlin-compiler` | `kotlinc` | Kotlin/JVM compiler program name or path. |
| `--java` | `java` | Java executable for interpreter-only Kotlin/JVM execution. |

`generate`, `coverage`, `guided`, and `self-test` also accept `--seed` and `--size`.
`coverage` and `guided` use the same case-count default and range as `run`.
`self-test --cases` defaults to `8` and accepts `1` through `32`.

`benchmark` uses workload lists instead of `--cases`.
Its default lane is `all`.
It also accepts the C, Swift, Kotlin, and Java executable options from this table.
See [benchmark workloads](benchmarking.md) for sizes, seeds, cache states, and sample controls.

See [compiler lanes](workflows.md#compare-compiler-results) for reference executions, candidates, and C implementation assumptions.
Use [timeouts and storage](#timeouts-and-storage) for process limits.

## Optional Rust candidates

`run --rust-backend` accepts `ra-jit`, `rustd`, `cg-clif`, or `cg-gcc`.
Repeat the option to select more than one candidate.
It needs `--lane rust`, `--lane both`, or `--lane all`.
The CLI rejects Rust candidate selection for a lane without Rust execution.

The GCC configuration uses three options: `--gcc-backend`, `--gcc-sysroot`, and `--gcc-library`.
Supply all three together or omit all three.
A partial set is an argument error.
Selecting `cg-gcc` also needs the external backend and its matching runtime inputs.

See [optional Rust backend setup](workflows.md#select-optional-rust-backends) before you select these candidates.
A requested but unavailable tool is not a successful or skipped comparison.

## Timeouts and storage

`--timeout-ms` accepts `1` through `3600000` milliseconds where the command exposes that option.
A process timeout is not a whole-campaign deadline.
Validation adapters can apply check-specific limits.

| Command | Default `--timeout-ms` |
| --- | --- |
| `run`, `guided` | `10000` |
| `self-test` | `300000` |
| `benchmark`, validation common options | `30000` |

`replay` and `reduce` use the saved case configuration.
`coverage` does not expose `--timeout-ms`.
Do not assume every workflow command accepts the same limits.

Storage options are available on `coverage`, `guided`, `self-test`, `benchmark`, and validation checks.
`run`, `generate`, `replay`, and `reduce` do not expose those storage options.
See [storage controls](workflows.md#control-run-storage) for defaults, byte-count rules, and cleanup behavior.
Process and storage limits do not create a security sandbox.

## Nested validation commands

Place family options before the nested action.
For `source-fuzz`, `--out`, `--toolchain`, and `--timeout-ms` belong to the family.
`--trials` and `--seed` belong to its `campaign` action.

```sh
mkdir -p runs
OPTIONS_DIR="$(mktemp -d "$PWD/runs/options.XXXXXX")"
./target/debug/compiler-lab validate source-fuzz \
  --out "$OPTIONS_DIR/source-fuzz" \
  campaign --trials 1 --seed 1
```

This command compiles one source-mutation trial without program execution.
A successful check returns exit code `0` and writes `$OPTIONS_DIR/source-fuzz/report.json`.
Read the [source-mutation contract](validation.md#source-mutations) before you interpret compilation outcomes.

## Replay configuration

`replay` and `reduce` use the saved `case.json` and `config.json`.
They do not accept `--lane`, `--seed`, `--size`, or `--timeout-ms` overrides.
Saved Swift, Kotlin, and Java executable selections also remain in effect.
A bundle can still need external tools and original workspace evidence.
See [replay bundles](results.md#replay-bundles) for input files and portability limits.

## Machine-readable evidence

Check `schema` and the recorded tool versions before you interpret a report.
The name `report.json` does not identify one universal report format.
Keep integer values exact when you read or rewrite case data.
See [integer precision](results.md#integer-precision), [outcomes](results.md#outcomes), and [exit codes](results.md#exit-codes).

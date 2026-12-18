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
- [Capability matrix](#capability-matrix).
- [Core and validation profiles](#core-and-validation-profiles).
- [Host lane doctor](#host-lane-doctor).
- [Native feedback and score options](#native-feedback-and-score-options).

## Inspect command help

The executable's `--help` output lists its accepted options.
The following compatibility profile defines the supported external boundary.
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
| `dataset`, `native-candidate` | Supply a new output path |
| `run`, `guided`, `replay`, `reduce`, `self-test` | Optional. Omission creates a unique directory under `runs/` |

Use a unique parent from `mktemp -d`, then give each command a new child path.
The [setup tutorial](getting-started.md#run-a-first-comparison) shows this pattern.
Preserve an existing evidence directory instead of reusing it for a new execution.

## Campaign options

This table applies to `run`.
Other commands can use the same option names with different defaults.

<!-- ste-disable paragraph-length sentence-length -->
| Option | Default | Accepted values or meaning |
| --- | --- | --- |
| `--cases` | `32` | `1` through `100000` generated cases |
| `--seed` | `1` | Unsigned 64-bit decimal integer, `0` through `18446744073709551615` |
| `--size` | `24` | `3` through `256` generated instructions |
| `--lane` | `clif` | See [compiler lanes](../README.md#compiler-lanes), including `both`, `native`, and `all`. |
| `--clif-profile` | `ordinary` | Comma-separated `ordinary` and `checked` profiles. Checked compilation needs a CLIF lane. |
| `--generation` | `scalar-v2` | `scalar-v2` emits case schema 2: a checksum over every step, operand kinds, save slots, narrow steps, and more operations. `scalar` keeps the schema 1 seed mapping. `bounded-buffers` adds valid load and store operations with bounded input and output buffers. `switch` holds one fixed switch shape |
| `--operations` | None | Comma-separated operation names from the version 1 catalogue. A set needs `scalar-v2` and excludes `--mask-seed` |
| `--mask-seed` | None | Unsigned 64-bit seed for one operation draw. It needs `--mask-count` |
| `--mask-count` | None | Operation count for the draw, `1` through `22`. It needs `--mask-seed` |
| `--semantic-budget` | `0` | Witness-search budget for the semantic trace. `0` turns the profile off |
| `--toolchain` | `1.99.0` | Rust toolchain for the Rust lane. A lane without Rust rejects the option |
| `--c-compiler` | `cc` | C compiler program name or path. A lane that generates no C rejects the option |
| `--cpp-compiler` | `c++` | C++ compiler program name or path. A lane without C++ rejects the option |
| `--compiler-matrix` | Disabled | Add Clang, GCC, TinyCC, and Zig C drivers. The C++ lane adds Clang, GCC, and Zig drivers. A lane without C or C++ rejects the option |
| `--zig-compiler` | `zig` | Zig 0.14 compiler program name or path. A lane without Zig or an enabled C/C++ compiler matrix rejects the option |
| `--go-compiler` | `go` | Go compiler program name or path. A lane without Go rejects the option |
| `--javac` | `javac` | Java compiler program name or path. A lane without Java rejects the option |
| `--ocaml-compiler` | `ocamlopt` | OCaml native compiler program name or path. A lane without OCaml, Rocq, or F* rejects the option |
| `--haskell-compiler` | `ghc` | Haskell compiler program name or path. A lane without Haskell rejects the option |
| `--node` | `node` | Node.js runtime program name or path. A lane without JavaScript rejects the option |
| `--bend-compiler` | `bend` | Bend frontend path. Generated C uses `--c-compiler`. A lane without Bend rejects the option |
| `--rocq-compiler` | `coqc` | Rocq compiler program name or path. A lane without Rocq rejects the option |
| `--fstar-compiler` | `fstar.exe` | F* frontend program name or path. A lane without F* rejects the option |
| `--lean-compiler` | `lean` | Lean frontend program name or path. A lane without Lean rejects the option |
| `--lake` | `lake` | Lake driver for Lean projects. A lane without Lean rejects the option |
| `--leanc` | `leanc` | Lean C compiler driver. A lane without Lean rejects the option |
| `--ocamlfind` | `ocamlfind` | Package driver for extracted OCaml and Zarith. A lane without OCaml, Rocq, or F* rejects the option |
| `--swift-compiler` | `swiftc` | Swift compiler program name or path. A lane without Swift rejects the option |
| `--kotlin-compiler` | `kotlinc` | Kotlin/JVM compiler program name or path. A lane without Kotlin rejects the option |
| `--java` | `java` | Java executable for Java and Kotlin/JVM execution. A lane without Java or Kotlin rejects the option |
| `--iverilog` | `iverilog` | Icarus Verilog program path for the Verilog lane. A lane without Verilog rejects the option |
| `--vvp` | `vvp` | Icarus runtime program path for the Verilog lane. A lane without Verilog rejects the option |
| `--verilator` | `verilator` | Verilator program path for the Verilog lane. A lane without Verilog rejects the option |
| `--souffle` | `souffle` | Souffle engine path for the Datalog lane. A lane without Datalog rejects the option |
| `--swipl` | `swipl` | SWI-Prolog program path for the Prolog lane. A lane without Prolog rejects the option |
| `--scryer-prolog` | `scryer-prolog` | Scryer Prolog program path for the Prolog lane. A lane without Prolog rejects the option |
| `--tpl` | `tpl` | Trealla Prolog program path for the Prolog lane. A lane without Prolog rejects the option |
| `--csc` | `csc` | CHICKEN compiler program path for the CHICKEN lane. A lane without CHICKEN rejects the option |
| `--csi` | `csi` | CHICKEN interpreter program path for the CHICKEN lane. A lane without CHICKEN rejects the option |
| `--chicken-inject-fixnum-arithmetic` | Disabled | Add a `csc -fixnum-arithmetic` fault control backend. A lane without CHICKEN rejects the option |
<!-- ste-enable paragraph-length sentence-length -->

A supplied tool option needs a consumer, even when its value equals the default.
Ordinary runs that omit these options keep their normal defaults.
Saved replay bundles keep materialized defaults for inactive tools.

`generate`, `run`, and `guided` accept `--operations`, `--mask-seed`, and `--mask-count`.
Select one explicit list or one seeded draw.
The CLI rejects an empty list, a duplicate name, an unknown name, a partial draw, and a profile other than `scalar-v2`.
The rejection occurs before the first trial.
A mask freezes one operation set for the campaign.
The report records the mask and the trial identity.
Each retained bundle with a mask holds `operation-mask.json`.
The binding records the policy version, the mask digest, and the case bytes.
`replay` and `reduce` reject changed case bytes, a changed mask, or a binding from another mask.
A reduced case keeps the original mask even when it uses fewer operations.
An absent mask field in an old configuration or bundle decodes as no mask.


`generate`, `coverage`, `guided`, and `self-test` also accept `--seed` and `--size`.
`generate`, `guided`, `run`, and `generator-metrics` accept `--generation`.
`coverage` and `guided` use the same case-count default and range as `run`.
`self-test --cases` defaults to `8` and accepts `1` through `32`.
`self-test --rust-backend` adds a candidate with `ra-jit`, `rustd`, `cg-clif`, or `cg-gcc`, and it can repeat.

`generator-metrics` measures how well generated cases expose single-step miscompiles.
It defaults to 120 cases and accepts the bounds of `run`.
With `--generation bounded-buffers`, it reports [omitted store outcomes](development.md#omitted-stores-in-bounded-buffer-cases) instead of scalar fault rates.
See [generator detection](development.md#measure-generator-detection).

`benchmark` uses workload lists instead of `--cases`.
Its default lane is `all`.
It also accepts the language tool selections and `--compiler-matrix` from this table.
See [benchmark workloads](benchmarking.md) for sizes, seeds, cache states, and sample controls.

See [compiler lanes](workflows.md#compare-compiler-results) for reference executions, candidates, and C implementation assumptions.
Use [timeouts and storage](#timeouts-and-storage) for process limits.

A lane that does not run a selected language rejects that language's compiler option.
The option is an invalid argument with exit code `2`.
The error names the need, such as `--go-compiler needs a Go lane`.
`config.json` records every supplied value for an accepted run.

## Optional Rust candidates

`run --rust-backend` accepts `ra-jit`, `rustd`, `cg-clif`, or `cg-gcc`.
Repeat the option to select more than one candidate.
It needs `--lane rust`, `--lane both`, `--lane native`, or `--lane all`.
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
A generated bundle keeps the `run` default `10000` in its saved configuration.
Validation adapters can apply check-specific limits.

| Command | Default `--timeout-ms` |
| --- | --- |
| `run`, `guided` | `10000` |
| `self-test` | `300000` |
| `benchmark`, validation common options | `30000` |
| `rtl-protocol` common options | `30000` |

`replay` and `reduce` use the saved case configuration.
A bundle entry that is a directory is invalid, and the error says it is not a file at that path.
`coverage` does not expose `--timeout-ms`.
Do not assume every workflow command accepts the same limits.

Storage options are available on `coverage`, `guided`, `self-test`, `benchmark`, `dataset`, `native-candidate`, and validation checks.
`run`, `generate`, `replay`, and `reduce` do not expose those storage options.
See [storage controls](workflows.md#control-run-storage) for defaults, byte-count rules, and cleanup behavior.

`coverage`, `guided`, and `self-test` accept `--manifest-path PATH`, which defaults to `Cargo.toml`.
`guided` also accepts `--build-cache`, `--max-cache-mib`, and `--max-reduction-evaluations`.
`run` accepts `--semantic-budget COUNT`, which defaults to `0` and turns the semantic trace off.
`guided` accepts `--budget COUNT` for witness search and `--retention compiler-region`, `semantic`, or `both`.

`--retention semantic` needs a positive `--budget`.
A zero budget with semantic-only retention causes exit `2` before output creation or compiler preparation.

See [compiler coverage](coverage.md) for the cache and reduction limits.
Process and storage limits do not create a security sandbox.

## Nested validation commands

Place family options before the nested action.
For `source-fuzz`, `--out`, `--toolchain`, `--timeout-ms`, `--max-storage-mib`, and `--min-free-mib` belong to the family.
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
Saved language tool selections and compiler-matrix settings also remain in effect.
A masked bundle also checks `operation-mask.json` against the saved mask and the case bytes.
A changed or absent binding needs a new bundle.
A bundle can still need external tools and original workspace evidence.
See [replay bundles](results.md#replay-bundles) for input files and portability limits.

Checked CLIF bundles also retain compilation receipts and generated CLIF for every selected optimization.
Replay checks the Case, CLIF, compiler executable, effective settings, target, ISA flags, and machine-code identity.
A changed or absent checked receipt needs new evidence.

`validate elf-facts` accepts exactly one of `--request` and `--replay`.
Its logical inventory binds input bytes independently of physical paths.
Replay also checks producer, decoder, query, schema, and scope identities.
See [bounded ELF facts](validation.md#bounded-elf-facts) for the pinned shell, fixed queries, limits, and runtime boundaries.

## Machine-readable evidence

Check `schema` and the recorded tool versions before you interpret a report.
The name `report.json` does not identify one universal report format.
Keep integer values exact when you read or rewrite case data.
See [integer precision](results.md#integer-precision), [outcomes](results.md#outcomes), and [exit codes](results.md#exit-codes).

## Native feedback and score options

`dataset --case PATH --out DIR` exports an ordinary teacher corpus and a comparison policy per semantic record.
`PATH` is one case JSON file, such as the `case.json` of a generated bundle, not the bundle itself.
An absent or unreadable case file is an invalid argument with exit `2`. The message names the path.
A malformed case file is invalid too, and the error names the file.
A directory in place of a case file is invalid, and the error says it is not a file at that path.
`--attempt-budget N` defaults to 1 and accepts `1` through `1000`.
`--feedback-budget N` defaults to 0 and accepts `0` through `4294967295`.
The comparison policy and input identities appear in `comparison.json`.
The feedback record stays public. Keep `evaluator/scored.json` and the comparison ledger private.
Each held-out record writes `eval/<identity>/evaluator/scored.json` with mode `0600`.
An export with no held-out record writes no `evaluator` directory.

`native-candidate --case PATH --assembly PATH --out DIR` retains the ordinary single-attempt workflow.
An absent `--case` or `--assembly` file is an invalid argument with exit `2`. The message names the path.
It checks the case inputs, not an independently held-out set.
`--comparison DIR` selects one exported semantic-record directory instead of `--case`.
The directory needs `comparison.json` and `feedback.json`.
Add `--feedback` for a feedback-only check.
Without `--feedback`, the command freezes the final candidate and scores the first and final candidates.
Supply `--assembly PATH` for both stages.

Each feedback submission consumes an attempt and one feedback call.
Final submission can reuse the last source. A different final source consumes another attempt.
The ledger rejects exhausted budgets, changed policies, and another final command.
`--replay DIR` rechecks a retained intermediate or final bundle without a model call.
Replay does not authorize another candidate selection against the original scored set.

`--proofs-root PATH` applies to final scoring, not feedback.
See the [complete feedback scenarios](workflows.md#compare-feedback-with-a-first-attempt) and [report fields](results.md#native-feedback-and-score-reports).


## Capability matrix

`compiler-lab capabilities [--out DIR]` prints one versioned JSON matrix to standard output.
The optional `--out DIR` also writes `capabilities.json` in the selected directory.
Schema `1` lists selectors, execution lanes, benchmark families, validation profiles, and shared tool dependencies.
Read `scope` first. The matrix keeps three facts apart.
Compiled support says that dispatch or admission code selects an entry.
Host presence comes from a PATH lookup on the current machine.

This lookup does not execute a tool, and `host.exercised` stays `false`.
No entry carries evidence from a verification run, and each `evidence.state` is `unverified`.
Each backend records its operation states and one reason for each state.
An `unsupported` state means that the dispatch code does not select the operation.
An `unavailable` state appears in consumer plans when a required host tool is absent.
A present tool is not proof, and type checking is not a proof.

Read `reference_backends` before you plan a reduction.
Read `benchmark_families` before you plan a measurement.
The inventory derives lane, reduction, benchmark, and profile entries from the live dispatch code.
A runtime consistency check rejects a stale table.
The command does not replace family-specific reports with one universal assurance claim.

The [capability consumer](../examples/capabilities.py) chooses supported work and reports each rejection:

```sh
./target/debug/compiler-lab capabilities --out runs/capabilities
python3 examples/capabilities.py runs/capabilities/capabilities.json --choose --operation reduction
python3 examples/capabilities.py runs/capabilities/capabilities.json --backend zig --operation reduction
python3 examples/capabilities.py runs/capabilities/capabilities.json --profile wasm-proof
```

The example reports an execution lane that supports no reduction as `unsupported`.
It reports an absent tool as `unavailable`, not as success.
It rejects a matrix that claims a tool run or verified evidence.
It needs only Python's standard library.

## Core and validation profiles

The default Cargo features compile `spacewasm`, `validation-schema`, and `validation-verus`.
A core build disables these features with `--no-default-features`.
Core keeps `generate`, the `run` comparison, `reduce`, and `replay`.
Core also keeps the CLIF, Rust, C, C++, Zig, and Wasm lanes.

`compiler-lab validate --help` lists the compiled checks.
When an optional check is absent, the help ends with a "Checks not compiled in this binary" block.
Each line names the check and its feature.

`compiler-lab capabilities` reports the same split.
`profiles` lists the compiled checks.
`disabled_profiles` lists each absent check and its `required_feature`.
`disabled_wasm_mode` names the absent SpaceWasm strategy and its feature.
These entries describe compiled support only.
They do not show that a check ran.

A disabled check exits with code `2` and prints this line to standard error:

```text
error: validate repair is not compiled. Build with --features validation-verus.
```

The CLI rejects the command before it reads the remaining arguments.
No disabled check writes a report or a partial bundle.

A schema `1` replay bundle keeps its lane, configuration, and result meaning under both profiles.
Core replays a supported lane and keeps the saved report schema.
Core does not rewrite the bundle.
A bundle that needs an absent optional check stays optional evidence.
The inventory marks that directory as optional and does not invent a command.
A Wasm bundle replays the compiled strategies.
The SpaceWasm strategy reports `unavailable` when `spacewasm` is absent.
A core bundle replays under the default profile with the same schema and result semantics.

The [validation inventory](../nix/validation-inventory.py) joins this help, the capability matrix, and the tracked `validation/` directories.
It records a blocked receipt as optional evidence.
It rejects a missing row, an invented command, and a mismatched feature.

## Host lane doctor

`compiler-lab doctor [--format text|json]` checks for the default tools without execution.
It lists the C (`cc`), C++ (`c++`), and JavaScript (`node`) probes.
Use `capabilities` for the full inventory.
The JSON report uses doctor schema `1`. It does not change the capability schema.

`compiler-lab doctor --probe c --format json` runs one fixed fixture in a private temporary directory.
Select `c`, `cpp`, or `javascript`. Other known lane names report `disabled`.
The C and C++ probes need a native compiler, headers, and linker.
The JavaScript probe needs Node.js. Active probes need Linux or macOS.

Use `--c-compiler`, `--cpp-compiler`, or `--node` to select an installed executable.
Use only trusted executables. Doctor does not install tools or start network setup.

The probe queries the tool version, builds a native executable where applicable, and checks for the integer `42`.
Version, build, and execution share a ten-second deadline and a 64 KiB raw capture budget.
Both formats report the stage, tool path, measured version, expected and actual values, outcome, and applicable remediation.
The version is `null` if doctor did not get it. A `pass` applies only to this fixture and tool on this host.

| Exit | Meaning |
| --- | --- |
| `0` | Discovery completed with `unprobed`, `missing`, or discovery `error` rows, or the requested fixture reported `pass`. |
| `1` | The requested probe reported `missing`, `disabled`, `error`, or `timeout`. |
| `2` | The CLI rejected the arguments or could not write the report. |


## External compatibility profile



Profile `compiler-lab-cli-v1` covers package versions `0.1.x`.
It supports explicit `generate`, `run`, `replay`, and `benchmark` command forms through subprocess execution.
Select a report family and schema version before interpretation.
Package and schema versions are independent.

The profile does not freeze the languages selected by `all`, private worker commands, or internal Rust modules.
Use an explicit lane and retain the complete configuration.
Optional tools remain external prerequisites.
Replay needs a CLI that supports the saved configuration schema.

<!-- ste-disable paragraph-length sentence-length -->
| Family | Selection | Supported schema |
| --- | --- | --- |
| Campaign | `run` output, `campaign.json` | 1 |
| Case report | Executed bundle, `report.json` | 1 |
| Saved case | Bundle, `case.json` | 1 |
| Replay configuration | Bundle, `config.json` | 1 |
| Benchmark | `benchmark` output, `report.json`, kind `compiler-lab-benchmark` | 1 |
<!-- ste-enable paragraph-length sentence-length -->

Reports can add optional fields without a schema change.
New necessary fields, removed fields, or changed meanings need a new family schema.
Replay configurations reject unknown fields, so any new configuration field needs a new configuration schema.
Unversioned replay configurations precede this profile and are unsupported.
Consumers must reject unsupported versions instead of interpretation by filename.

Use the necessary fields in [the results contract](results.md#external-consumer-fields).
Keep unsigned 64-bit values exact.
Do not parse them through JavaScript `Number`.
Validation and proof families have their own checker gates and rejection controls.
The consumer also checks the `native-artifact`, `verus-artifact`, `repair-submit`, repair run/recheck, and `repair-semantics` report shapes.
The `native-artifact` reader needs a pass, two kernel runs, a result identity, a machine proof, and rejected controls.
Its `recheck` command invokes the family-specific assembly proof recheck and writes a fresh report.
Its `accept` command records a caller-run report and marks the mode `report-only`.
An inspection does not rerun the checker.
The other readers bind the recorded identities and acceptance gates.
They do not rerun the checkers.
The repair fixture is a shape control, not a fresh repair pass.
Dataset and native-candidate reports use separate schemas outside this compatibility profile.

The [external consumer example](../examples/consume.py) uses only Python's standard library and the public CLI.
It executes CLIF success, an unavailable-compiler control, generation, replay, and a compiler benchmark:

```sh
python3 examples/consume.py smoke \
  --lab ./target/debug/compiler-lab --out runs/consumer-smoke
python3 examples/consume.py inspect campaign runs/consumer-smoke/clif/campaign.json
python3 examples/consume.py inspect native-artifact validation/assembly-evidence/scalar-recheck.json
python3 examples/consume.py recheck native-artifact \
  --lab ./target/debug/compiler-lab --proofs-root .tools/assembly-proof-checker \
  --bundle runs/assembly-proof-scalar-recheck/recheck --out runs/native-recheck
python3 examples/consume.py accept native-artifact \
  --report validation/assembly-evidence/native-recheck-report.json \
  --command "the recorded recheck command" \
  --out validation/assembly-evidence/native-consumer.json
python3 examples/consume.py inspect verus-artifact src/validation/repair/submissions/artifact/report.json
python3 examples/consume.py inspect repair tests/fixtures/consumer/repair-submit.json
python3 examples/consume.py inspect repair tests/fixtures/consumer/repair-run.json
python3 examples/consume.py inspect repair-semantics tests/fixtures/consumer/repair-semantics.json
python3 -m unittest discover -s tests -p test_consumer.py
```

The example rejects incomplete positive evidence, unsupported schemas, missing companion files, rounded values, and false pass records.
It preserves non-success labels in the original reports.


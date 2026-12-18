# compiler-lab

Differential compiler tests for scalar 64-bit programs across native compilers and runtimes.

compiler-lab is a Rust CLI for compiler engineers and researchers who need repeatable tests across execution backends.
It turns a seed and case size into compiler comparisons, replay bundles, coverage feedback, and structured reports.

[Documentation](docs/index.md) · [Quick start](#quick-start) · [Results](docs/results.md) · [Contribute](CONTRIBUTING.md) · [Changelog](CHANGELOG.md)

## What the project does

- **Compare compilers.** Check reference and candidate results against an explicit integer model.
- **Preserve reproducible cases.** Save source, input data, compiler configuration, observations, and command evidence.
- **Reduce failures.** Minimize supported defects while the original failure predicate remains valid.
- **Guide case selection.** Retain successful cases that reach new Cranelift compiler source regions.
- **Validate explicit properties.** Check revisions, MIR, semantics, memory, targets, build systems, and finite protocols.
- **Measure repeatable workloads.** Retain raw benchmark samples with explicit cache states and compatible baseline comparisons.
- **Check scoped proofs.** Use optional external checkers for bounded semantics, exact artifacts, frozen statements, and source-level repair acceptance.

Matching outputs establish agreement for the selected program and inputs, not universal compiler correctness.
The [architecture guide](docs/architecture.md#claims-and-limits) defines these boundaries.

## Quick start

### 1. Build

Use the pinned Nix development shell:

```sh
nix develop
cargo build --locked
```

Without Nix, install rustup and a native C compiler, then execute `cargo build --locked`.
The repository selects Rust **1.99.0** through [`rust-toolchain.toml`](rust-toolchain.toml).
Native execution and process control need **Linux or macOS**.
Optional language lanes need their selected compilers or runtimes on `PATH`.
The pinned development shell supplies these tools.
See [setup](docs/getting-started.md) for devenv, package builds, offline dependencies, and platform limits.
Use the [release checks](docs/releasing.md#build-and-exercise-a-package) to verify an installed executable against the Cargo package version.

### 2. Compare native compiler lanes

```sh
mkdir -p runs
RUN_DIR="$(mktemp -d "$PWD/runs/quickstart.XXXXXX")"
./target/debug/compiler-lab run \
  --lane native --cases 4 --seed 1 --size 24 \
  --timeout-ms 120000 --out "$RUN_DIR/comparison"
```

This command selects Rust, C, C++, and Zig.
Each generated case contains 128 input pairs, including integer and shift boundaries.
The result folds the accumulator after every step into a checksum, so an early miscompile stays visible.
The C lane uses `cc` unless you select another compiler with `--c-compiler`.
For a smaller first comparison without external candidate compilers, use `--lane clif`.
Use `--lane all` for every language and extraction path. Missing selected tools remain explicit non-success results.

### 3. Inspect the evidence

A successful run includes this summary:

```text
case 1 seed 1: pass
case 2 seed 2: pass
case 3 seed 3: pass
case 4 seed 4: pass
Cases: 4 pass, 0 fail
```

The command writes `$RUN_DIR/comparison/campaign.json` and returns exit code `0` when all checks pass.
Failed cases receive replay bundles under `$RUN_DIR/comparison/failures/`.
Each quick-start run creates a unique parent directory and preserves earlier evidence.
Read [results and evidence](docs/results.md) before you classify a disagreement as a compiler defect.

For other examples, explicit output directories must be new.
Run all commands from the repository root in the same shell.

### 4. Check failure reporting

The [unavailable-compiler control](docs/getting-started.md#exercise-a-failure-control) checks failure retention and replay with an intentionally absent C compiler.
It is an environment-failure test, not evidence of a compiler defect.

## Compiler lanes

<!-- ste-disable paragraph-length sentence-length -->
| Lane | Comparison |
| --- | --- |
| `clif` | Cranelift interpreter and native `none`, `speed`, and `speed_and_size` modes |
| `rust` | rustc O0 and O2, with optional ra-jit, rustd, cg-clif, or cg-gcc candidates |
| `c` | C11 at O0 and O2 |
| `cpp` | C++20 at O0 and O2 |
| `zig` | Zig 0.14 at Debug and ReleaseSafe |
| `go` | Go with disabled optimization and default compilation |
| `java` | The same javac bytecode under interpreter-only and default JVM execution |
| `wasm` | The same Core Wasm module through Wasmtime Cranelift, Winch, and the spacewasm interpreter |
| `swift` | The same Swift source at `-Onone` and `-O` |
| `kotlin` | Kotlin/JVM bytecode with disabled and default optimization, both under `java -Xint` |
| `ocaml` | OCaml native compilation with classic rules and `-O3` |
| `haskell` | GHC at O0 and O2 with strict loop accumulators |
| `javascript` | Node.js BigInt runtime execution with explicit 64-bit normalization |
| `bend` | Bend 2 type checks and generated C at O0 and O2 |
| `rocq` | Rocq checks, normalized integers, and extracted OCaml with classic rules and `-O3` |
| `fstar` | F* verification, OCaml extraction, and native classic/O3 execution |
| `lean` | Lean 4.33 kernel checks, interpreter execution, and native O0/O2 compilation. |
| `verilog` | One module and testbench through Icarus Verilog, and Verilator at O0 and O3 |
| `datalog` | One stratified Souffle program, interpreted and compiled natively |
| `prolog` | One program through SWI-Prolog, Scryer Prolog, and Trealla, with an SWI `-O` mode |
| `chicken` | One CHICKEN Scheme program through `csi`, `csc -O0`, and `csc -O3`, with a fixnum fault control |
<!-- ste-enable paragraph-length sentence-length -->

`both`, `native`, and `all` select combinations of those lanes.
`clif` is the default.
`both` selects Rust and CLIF.
`native` selects Rust, C, C++, and Zig.
`all` selects every lane, including all native languages and extraction paths.
Missing selected tools produce explicit non-success observations.

C and C++ share unsigned wrapping arithmetic, shifts masked to 0 through 63, sign-bit ordering, and unsigned sign-fill helpers.
They do not use implementation-defined signed shifts or out-of-range signed conversions.
Use `--compiler-matrix` to add Clang, GCC, TinyCC, and Zig C-family drivers.
TinyCC runs at O0 only.
Compiler commands, source hashes, versions, and process results remain separate evidence.
See [comparison workflows](docs/workflows.md) for references, backend setup, result classes, and timeouts.

## Commands

| Command | Purpose |
| --- | --- |
| [`generate`](docs/workflows.md#generate-and-replay-a-case) | Create a deterministic case bundle without execution |
| [`generator-metrics`](docs/development.md#measure-generator-detection) | Measure how well generated cases expose single-step miscompiles |
| [`run`](docs/workflows.md#compare-compiler-results) | Execute a comparison campaign and retain failures |
| [`replay`](docs/workflows.md#generate-and-replay-a-case) | Repeat a saved case with its recorded configuration |
| [`reduce`](docs/workflows.md#reduce-a-failed-case) | Minimize a supported, reproducible failure |
| [`coverage`](docs/coverage.md#export-a-fixed-campaign) | Export fixed-campaign LLVM coverage for Cranelift |
| [`guided`](docs/coverage.md#run-a-guided-campaign) | Select cases from live compiler coverage feedback |
| [`self-test`](docs/workflows.md#test-compiler-lab-itself) | Compile compiler-lab through selected adapters and compare semantic probes |
| [`benchmark`](docs/benchmarking.md) | Measure component and compiler workloads |
| [`capabilities`](docs/cli-reference.md#capability-matrix) | Print the versioned capability matrix as JSON |
| [`validate`](docs/validation.md#command-selection) | Execute compiler, C-library, protocol, build-system, or proof checks |
| [`dataset`](docs/workflows.md#dataset-export-and-native-candidates) | Export teacher records and fixed structural splits. |
| [`native-candidate`](docs/workflows.md#dataset-export-and-native-candidates) | Check external assembly inside the selected security boundary. |

Use the [CLI reference](docs/cli-reference.md) for defaults, accepted ranges, output paths, and option constraints.

Inspect exact options with the CLI:

```sh
./target/debug/compiler-lab --help
./target/debug/compiler-lab run --help
./target/debug/compiler-lab validate --help
```

## Documentation

Start with the [documentation index](docs/index.md), then select a guide:

- [Setup and first run](docs/getting-started.md): requirements, Nix, devenv, Cargo, and common setup failures.
- [CLI reference](docs/cli-reference.md): options, limits, nested commands, and replay configuration.
- [Results and evidence](docs/results.md): report fields, outcomes, replay inputs, failure diagnosis, and safe evidence distribution.
- [Compiler workflows](docs/workflows.md): backend selection, replay, reduction, self-tests, storage, and compiler updates.
- [Coverage](docs/coverage.md) and [benchmarks](docs/benchmarking.md): campaign feedback, build reuse, measurements, and baseline comparisons.
- [Compiler validation](docs/validation.md) and [build systems](docs/build-systems.md): check selection, tools, reports, controls, and platform limits.
- [Formal verification](docs/formal-verification.md) and [proof workflows](docs/proof-workflows.md): prerequisites, acceptance gates, exact claims, and trust assumptions.
- [Architecture](docs/architecture.md) and [development](docs/development.md): source structure, contribution checks, and CI scope.

## Project checks

The pinned devenv tasks provide the combined developer checks:

```sh
devenv tasks run lab:check
devenv tasks run lab:smoke
```

`lab:check` runs native protocols, format checks, Clippy, and Rust tests.
`lab:smoke` executes four cases through Rust, C, C++, and Zig.
See [development checks](docs/development.md) for individual commands, Nix package checks, CI scope, and optional dependencies.

## Contribute and deliver

Start with [CONTRIBUTING.md](CONTRIBUTING.md) for focused changes, defect reports, and review evidence.
Use the [handoff and release guide](docs/releasing.md) for source delivery, binary records, checks, and distribution limits.
Find the current package version in [Cargo.toml](Cargo.toml).
The changelog records project changes, not a guarantee that every optional check passes on every host.

## Scope and limits

The generated language contains 64-bit integer operations, branches, and bounded loops.
It does not cover arbitrary Rust or CLIF source, unrestricted programs, or every target ISA.
Native comparisons exercise the host ISA.
Ordinary comparison workers provide process limits, not a security sandbox.
C and C++ need exact-width `uint64_t` support, not implementation-defined signed conversion or shift behavior.

Optional tools need separate setup.
Some proof and repair workflows also need external source archives, private inputs, or platform-specific runtimes.
A fresh checkout does not contain ignored tools, caches, or historical run evidence.
Unavailable, unsupported, unverified, and resource-limited results remain separate from successful checks.

## License

Use compiler-lab under either the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your choice.
Both license files use `compiler-lab contributors` attribution.
External tools, models, and source corpora retain their own licenses and redistribution conditions.
See the [distribution guidance](docs/releasing.md#external-inputs-and-licenses).

# Compiler comparison workflows

[Documentation index](index.md) · [Setup](getting-started.md) · [Results](results.md).

Use these workflows to compare compilers, preserve cases, reproduce failures, and reduce supported defects.
Run commands from the repository root after `cargo build --locked`.
Every explicit output directory must be new.

## Contents

- [Compare compiler results](#compare-compiler-results).
- [Select optional Rust backends](#select-optional-rust-backends).
- [Swift and Kotlin](#swift-and-kotlin).
- [Generate and replay a case](#generate-and-replay-a-case).
- [Read results and evidence](results.md).
- [Reduce a failed case](#reduce-a-failed-case).
- [Test compiler-lab itself](#test-compiler-lab-itself).
- [Control run storage](#control-run-storage).
- [Compare compiler versions](#compare-compiler-versions).

## Compare compiler results

```sh
./target/debug/compiler-lab run \
  --lane both --cases 32 --seed 1 --size 24 \
  --timeout-ms 30000 --out runs/comparison
```

The default lane is `clif`.
The `both` lane selects Rust and CLIF.
Use `all` to add C, Wasm, Swift, and Kotlin.

| Lane | Reference | Candidates |
| --- | --- | --- |
| `clif` | Cranelift interpreter, checked against the integer model | Native Cranelift at `none`, `speed`, and `speed_and_size` |
| `rust` | rustc O0, checked against the integer model | rustc O2 and selected daemon or codegen backends |
| `both` | Rust and CLIF references | Rust and CLIF candidates |
| `c` | C at O0, checked against the integer model | The same source at O2 |
| `wasm` | Integer model | Wasmtime Cranelift and Winch |
| `swift` | Swift at `-Onone`, checked against the integer model | The same source at `-O`. |
| `kotlin` | Kotlin/JVM with `-Xno-optimize`, checked against the integer model | Default Kotlin/JVM bytecode optimization. |
| `all` | All lane references | Rust, CLIF, C, Wasm, Swift, and Kotlin candidates. |

Generated cases use 116 input pairs.
Inputs cover zero, integer limits, shift boundaries, bit patterns, and seeded random values.
Use `--size` to select the generated step count.
Loops execute at most 32 iterations.
Integer arithmetic wraps explicitly, and shifts use masked counts.
See the [architecture and semantics](architecture.md#case-language).

The process timeout is separate from the total campaign duration.
Use [campaign options](cli-reference.md#campaign-options) for defaults, accepted ranges, and candidate constraints.
A cold compiler build can need a longer deadline.

The C lane uses `cc` by default.
Select another compiler with `--c-compiler`.
Both C optimization levels use the same source.
The source uses unsigned arithmetic, masked shifts, and an explicit rotate helper.
A missing compiler produces `unavailable`.
Compile and execution failures remain campaign observations.

Signed C operations also need the [documented implementation behavior](architecture.md#c-compiler-assumptions).

The Wasm lane compiles the same generated Core Wasm module with two explicit Wasmtime strategies.
Separate workers enforce the selected process timeout.
Bundles retain the module, strategy, version, and module hash.

## Swift and Kotlin

```sh
./target/debug/compiler-lab run \
  --lane swift --cases 4 --timeout-ms 120000 --out runs/swift
./target/debug/compiler-lab run \
  --lane kotlin --cases 4 --timeout-ms 120000 --out runs/kotlin
```

The Swift lane uses `swiftc` and emits native executables.
It uses explicit wrap arithmetic, bit-preserving signed conversions, and masked shifts.
The Kotlin lane uses primitive `Long` bit patterns and JDK unsigned operations.
It emits an executable JAR with the Kotlin runtime.

Both Kotlin modes execute through `java -Xint -jar`.
This disables JVM JIT compilation and isolates Kotlin bytecode optimization.
Kotlin/Native and Kotlin/JS are outside this lane.

The pinned development shells supply Swift, Kotlin, and a JDK.
Without Nix, install compatible tools on `PATH`.
Use `--swift-compiler`, `--kotlin-compiler`, and `--java` to select executable paths.
These options also apply to `benchmark` and persist in replay configuration.
A missing executable produces `unavailable`, not a skipped comparison.

## Select optional Rust backends

Optional candidates need `--lane rust`, `both`, or `all`.
The lab does not replace a missing requested backend with another compiler.

### Compiler daemons

Install binaries from [ra-jit releases](https://github.com/indexable-inc/ra-jit/releases) and [rustd releases](https://github.com/DioxusLabs/rustd/releases).
Keep each Cargo plugin beside its companion executables.
For repository-local tools:

```sh
export PATH="$PWD/.tools/bin:$HOME/.cargo/bin:$PATH"
./target/debug/compiler-lab run \
  --lane rust --rust-backend ra-jit --rust-backend rustd \
  --cases 8 --timeout-ms 30000 --out runs/daemons
```

The lab retains one Cargo workspace per compiler and optimization level.
Later cases change source in that workspace.
References use the selected rustc directly, without compiler wrappers.
The lab leaves global Cargo configuration unchanged.

A successful build alone does not establish daemon execution.
Adapters need backend-specific build markers and preserve command output and daemon status.
A cold ra-jit build can use Cargo before its worker is ready.
That result remains `unverified`, even if outputs agree.
Later cases can use the ready daemon.

Daemon processes can remain alive until their idle timeout.
The lab does not stop global daemons that other programs can use.

### Rust Cranelift backend

The codegen shell supplies the pinned nightly and Cranelift preview component:

```sh
nix develop .#codegen --command cargo run --locked -- run \
  --lane rust --rust-backend cg-clif \
  --toolchain nightly-2026-10-19 \
  --cases 8 --timeout-ms 30000 --out runs/cg-clif
```

Both optimization levels compare against a matched LLVM reference.
The adapter records backend, rustc, and sysroot file hashes.
A missing preview component produces `unavailable`.

### Rust GCC backend

The Linux-only GCC shell supplies the backend library, matching sysroot, and patched libgccjit:

```sh
nix develop .#gcc
cargo run --locked -- run \
  --lane rust --rust-backend cg-gcc \
  --toolchain nightly-2026-10-19 \
  --gcc-backend "$COMPILER_LAB_GCC_BACKEND" \
  --gcc-sysroot "$COMPILER_LAB_GCC_SYSROOT" \
  --gcc-library "$COMPILER_LAB_GCC_LIBRARY" \
  --cases 8 --timeout-ms 120000 --out runs/cg-gcc
```

The Nix sysroot build uses GCC for the standard library.
GCC executes at O0 and O2 against the integer model and matched LLVM reference.
Command archives retain backend, library, sysroot, target, compiler version, and flags.
Missing files cause failure.

## Generate and replay a case

```sh
mkdir -p runs
CASE_DIR="$(mktemp -d "$PWD/runs/case.XXXXXX")"
./target/debug/compiler-lab generate \
  --seed 42 --size 24 --out "$CASE_DIR/original"
./target/debug/compiler-lab replay \
  "$CASE_DIR/original" --out "$CASE_DIR/replay"
```

`generate` creates a CLIF-lane bundle without execution.
`replay` executes the saved configuration and records current compiler identities in a separate directory.
It leaves the original bundle unchanged.
Failure bundles retain the lane, toolchain, compiler paths, Rust candidates, GCC paths, and timeout.

See [replay bundle contents](results.md#replay-bundles) for the saved files and configuration.
Read [results and evidence](results.md) for report fields, outcomes, exit codes, and failure diagnosis.
Preserve the complete campaign output when reproduction needs workspace snapshots or compiler command archives.

## Reduce a failed case

Select an actual bundle from your campaign's `failures/` directory.
For a failure at case zero with seed one:

```sh
./target/debug/compiler-lab reduce \
  runs/comparison/failures/case-000000-seed-1 \
  --max-evaluations 128 --out runs/reduced-case
```

A successful campaign does not contain this example failure bundle.
Do not create an artificial failure directory.

The reducer first reproduces the selected failure.
It removes input rows and step chunks, then simplifies constants, branches, and loops.
Each accepted change must preserve the backend, phase, failure type, and valid reference results.

The output retains `original/`, a replay bundle, and `reduction.json`.
The report records evaluations, accepted changes, diagnostics, and final reproduction.
The evaluation limit includes reproduction checks.
A limit of one only rechecks the original case.
A complete search establishes a local minimum for the listed transformations, not a global minimum.

Supported targets include verified mismatches and numeric exit failures.
Compiler failures need a verified panic diagnostic.
The reducer rejects reference defects, environment failures, unavailable tools, unverified compilers, timeouts, invalid output, and signal exits.

C, Swift, and Kotlin observations lack the compiler-verification record that the reducer needs.
Their failures are not reduction targets.

A successful reduction preserves the defect.
It does not repair the compiler.

## Test compiler-lab itself

The default self-test compares compiler-lab builds at rustc O0 and O2:

```sh
./target/debug/compiler-lab self-test \
  --manifest-path Cargo.toml --cases 8 \
  --timeout-ms 180000 --out runs/self-check
```

Add `--rust-backend ra-jit` or `--rust-backend rustd` after [daemon setup](#compiler-daemons) to include those candidates.
The command preserves manifests, the lockfile, the toolchain file, and Rust sources under `source/`.
Each compiler builds that snapshot in a separate target directory.
Each resulting binary executes the same deterministic probe.

The probe checks generation, JSON replay, integer evaluation, direct Cranelift, both Wasmtime strategies, and generated Rust execution.
It also checks nested panic recovery, thread panic recovery, an uncaught panic, destructor order, and process status.
Complete semantic results must match the successful rustc O0 reference.
Missing tools, unverified compilers, timeouts, and failed references cannot pass.

ra-jit receives a preparation build and a bounded readiness wait.
Cargo preparation does not count as daemon evidence.
Dependencies can still use rustc.
These observations do not establish independent compilation of every linked function or complete ABI and unwind correctness.

`config.json` retains the request.
`report.json` retains compiler evidence and decoded probe results.
Available daemon worker logs remain in command archives under `rust-workspaces/`.
Self-test reports use schema 4, and self-probe reports use schema 3.
Earlier probe schemas cannot satisfy the current Wasm and panic acceptance rules.

`cg-clif` and `cg-gcc` use `panic=abort` for self-tests.
Their reports list all three panic scenarios in `unsupported_panics`.
Numeric success can set `numeric_accepted: true`, but the full request remains `unsupported`, with `passed: false` and exit code `1`.
Self-test timing fields are not benchmark results.

## Control run storage

`guided`, `coverage`, `self-test`, and validation commands accept storage limits.
Ordinary `run`, `generate`, `replay`, and `reduce` commands do not expose these options.

| Option | Default | Boundary |
| --- | --- | --- |
| `--max-storage-mib` | 2048 MiB | Logical regular-file bytes inside the run directory |
| `--min-free-mib` | 1024 MiB | Available space on the run filesystem |

Example bounded campaign:

```sh
./target/debug/compiler-lab guided \
  --cases 128 --seed 1 --size 24 \
  --max-storage-mib 2048 --min-free-mib 1024 \
  --out runs/bounded-guided
```

The maximum counts file lengths, not allocated disk blocks.
Symbolic links do not add bytes from their targets.
Global Cargo caches, Nix builds, and daemon stores remain outside the run-size count.
The shared coverage cache has a separate size limit.

Guards check before child creation, during execution, and after exit.
Active checks occur about every 100 milliseconds.
A limit failure signals the child process group once and returns code `1`.
These guards are not disk quotas.
A child can exceed a limit between checks.

A child directory that disappears before its iterator opens does not cause a false storage error.
Other I/O errors stop the command.
A missing or replaced run root also stops the command.

| Command | Removed data | Preserved evidence |
| --- | --- | --- |
| `guided` | Successful trial directories and temporary build | Corpus, failures, commands, mapping cache, and instrumented executable |
| `coverage` | Private `.build` directory | LLVM JSON, summary, campaign report, commands, and `storage.json` |
| `self-test` | Owned compiler and probe build targets | Source snapshot, reports, worker logs, and compiled executables |

Cleanup rejects paths outside the run and symbolic links in the target path.
Cleanup errors remain in reports and prevent success.
Retained cases and failure bundles remain intact.

`guided.json` records limits, usage, `storage_limited`, `stop_reason`, and trial removal state.
Coverage records usage and build cleanup in `storage.json`.
Self-test reports include per-compiler cleanup results.
A storage stop marks pending compiler requests `storage_limit`.
A complete report can still contain failed requests.

A storage stop is a resource failure, not a compiler defect.
Reduction cannot accept it as the original defect.

## Compare compiler versions

1. Build baseline and candidate revisions in separate source checkouts with their own lockfiles.
2. Preserve each executable, dependency lock hash, compiler identity, and build profile.
3. Generate one bundle or select a retained coverage corpus.
4. Execute each binary's `replay` command against the same bundles, with separate output paths.
5. Compare complete result vectors with the integer model and between revisions.

Source coordinates can change between compiler releases.
Source-entry counts are therefore not directly comparable across versions.
Retained integer cases establish evidence for those cases on the host ISA, not all programs or daemon updates.
Use [benchmark baseline comparisons](benchmarking.md#compare-a-baseline) for performance measurements.

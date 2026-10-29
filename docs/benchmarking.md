# Reproducible benchmarks

[Documentation index](index.md) · [Setup](getting-started.md)

The `benchmark` command measures fixed seeds and case sizes without changes to compiler semantics.
It preserves raw samples, tool identities, and measurement settings.
Run all commands from the repository root and select a new output directory for each run.

## Contents

- [Check the measurement path](#check-the-measurement-path)
- [Measure a release build](#measure-a-release-build)
- [Select workloads](#select-workloads)
- [Interpret cache states](#interpret-cache-states)
- [Read reports](#read-reports)
- [Compare a baseline](#compare-a-baseline)
- [CI and measurement limits](#ci-and-measurement-limits)

## Check the measurement path

Build the CLI in the pinned shell, then execute a small campaign:

```sh
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab benchmark \
  --sizes 3 --seeds 1 --warmup 1 --samples 2 --iterations 10 \
  --min-free-mib 128 --out runs/benchmark-smoke
```

This debug run checks report production and measurement behavior.
It is not a published performance baseline.

## Measure a release build

Use one executable profile for every comparison:

```sh
nix develop --command cargo build --release --locked
nix develop --command ./target/release/compiler-lab benchmark \
  --sizes 3,24,96 --seeds 1,17 --warmup 2 --samples 10 \
  --iterations 100 --timeout-ms 120000 \
  --max-storage-mib 8192 --min-free-mib 1024 \
  --out runs/benchmark-baseline
```

The defaults select sizes `3,24,96`, seeds `1,17`, two warm-up samples, and ten measured samples.
Compiler samples execute one case.
`--iterations` controls operations per component sample.

## Select workloads

| Workload | Measurement |
| --- | --- |
| Generation | Deterministic case generation and input construction |
| Reference | Shared evaluator execution over every input pair |
| Emission | Separate Rust, CLIF, C, Core Wasm, Swift, and Kotlin emission. |
| Rust | Cargo compilation and execution at O0 and O2 |
| CLIF | Native compilation and execution at `none`, `speed`, and `speed_and_size` |
| C | Compilation and execution at O0 and O2 |
| Wasm | Separate Wasmtime Cranelift and Winch compilation and execution |
| Swift | Native compilation and execution at `-Onone` and `-O`. |
| Kotlin | JVM compilation with and without `-Xno-optimize`, then interpreter-only execution. |

Use `--group components` or `--group compilers` to select one workload family.
Use `--lane rust`, `clif`, `c`, `wasm`, `swift`, or `kotlin` to select compiler lanes.
`--lane all` selects all six.

Components use `Instant` wall time and `black_box` inputs and outputs.
Reference throughput counts input pairs.
Other workloads count cases.
Every compiler sample checks its result against the reference evaluator.

Optional Rust candidates use `--rust-backend cg-clif`, `cg-gcc`, `ra-jit`, or `rustd`.
The GCC candidate also needs its backend, sysroot, and library options.
See [backend setup](workflows.md#select-optional-rust-backends).
Daemon candidates use optimization level zero.
Unavailable requested tools cause failure, not an automatic rustc replacement.

Swift and Kotlin use `--swift-compiler`, `--kotlin-compiler`, and `--java` for executable selection.
Both Kotlin modes use `java -Xint`, so these measurements exclude JVM JIT compilation.

## Interpret cache states

| Scenario | State boundary |
| --- | --- |
| `cold` | New worker, tool setup, and private target directory for each sample |
| `warm` | One worker and prepared state across warm-up and measured samples |

Both scenarios run by default.
Use `--cache cold` or `--cache warm` to select one.
These names do not describe physical disk caches.
The command does not clear OS caches, shared Cargo state, or Nix stores.

Warm Rust samples retain Cargo products and do not rewrite unchanged source.
C, Swift, Kotlin, and CLIF samples compile again.
Wasm samples retain the engine but compile a new module.
Each Kotlin execution starts a new interpreter-only JVM, including warm samples.
Reports keep each backend and optimization level separate.

## Read reports

The output directory contains `report.json`, raw sample evidence, and command archives.
Reports include the commit identity, dirty state, executable hash, dependency lock hash, CPU, OS, toolchains, seeds, sizes, flags, and cache settings.

Samples separate setup, compilation, execution, evidence overhead, and total case time.
Setup includes source preparation and runtime initialization.
Wasm setup also includes instantiation.
Rust subprocess times use the process timer's millisecond resolution.
Other Rust preparation remains in evidence overhead.

Cold samples also retain complete worker wall time.
Warm worker wall time describes the complete batch, not each sample.
Warm-up samples remain in the report but do not enter latency distributions or throughput.

Distributions include minimum, p50, p90, p99, maximum, and mean latency per work unit.
Failed or incomplete workloads receive no successful latency distribution.
Inspect outcomes before you compare numeric results.

## Compare a baseline

After the baseline run, repeat the same settings with a new output directory:

```sh
nix develop --command ./target/release/compiler-lab benchmark \
  --sizes 3,24,96 --seeds 1,17 --warmup 2 --samples 10 \
  --iterations 100 --timeout-ms 120000 \
  --max-storage-mib 8192 --min-free-mib 1024 \
  --baseline runs/benchmark-baseline/report.json \
  --out runs/benchmark-candidate
```

The comparison reports percentage changes in median total latency for matching workloads.
A positive change means greater latency.
Incompatible host, profile, or measurement settings prevent numeric comparison.
New, missing, failed, and changed workloads remain explicit.

## CI and measurement limits

The [benchmark workflow](../.github/workflows/benchmarks.yml) runs weekly and accepts manual requests.
It uses Linux and macOS hosts and retains raw reports for thirty days.
It does not add timing gates to correctness checks.

Host hardware, power state, background load, toolchain versions, and filesystem caches can change results.
Do not compare debug and release builds or interpret one smoke run as a statistical result.
Use the same workload and environment for baseline and candidate measurements.
For correctness evidence, use [compiler validation](validation.md) rather than timing alone.

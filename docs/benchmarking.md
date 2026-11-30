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
- [Compare repeated Wasm workloads](#compare-repeated-wasm-workloads)
- [Read reports](#read-reports)
- [Compare a baseline](#compare-a-baseline)
- [Compare nightly frontend jobs](#compare-nightly-frontend-jobs)
- [Compare nightly incremental edits](#compare-nightly-incremental-edits)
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
`--iterations` controls operations per component sample. It defaults to `100`.
It accepts `1` through `1000000`.
`--samples` accepts `2` through `10000`.
`--warmup` accepts `1` through `100`.

## Select workloads

<!-- ste-disable paragraph-length sentence-length -->
| Workload | Measurement |
| --- | --- |
| Generation | Deterministic case generation and input construction |
| Reference | Shared evaluator execution over every input pair |
| Emission | Separate Rust, CLIF, C, Core Wasm, Swift, and Kotlin emission |
| Rust | Cargo compilation and execution at O0 and O2 |
| CLIF | Native compilation and execution at `none`, `speed`, and `speed_and_size` |
| C | Compilation and execution at O0 and O2 |
| C++ | C++20 compilation and execution at O0 and O2 |
| Zig | Debug and ReleaseSafe native compilation and execution |
| Go | Disabled optimization and default native compilation |
| Java | Identical javac bytecode under interpreter-only and default JVM execution |
| OCaml | Native classic rules and `-O3` |
| Haskell | GHC O0 and O2 |
| JavaScript | Node.js BigInt runtime execution, without a native compilation phase. Its compilation interval is zero. |
| Wasm | Separate Wasmtime Cranelift and Winch compilation and execution |
| Swift | Native compilation and execution at `-Onone` and `-O` |
| Kotlin | JVM compilation with and without `-Xno-optimize`, then interpreter-only execution |
<!-- ste-enable paragraph-length sentence-length -->


Use `--group components` or `--group compilers` to select one workload family.
Use the [documented lane names](cli-reference.md#campaign-options) to select compiler lanes.
`--lane native` selects Rust, C, C++, and Zig.
`--lane all` selects every language lane.
The table above lists the thirteen measured lanes.


Components use `Instant` wall time and `black_box` inputs and outputs.
Reference throughput counts input pairs.
Other workloads count cases.
Every compiler sample checks its result against the reference evaluator.

Select `--clif-profile ordinary,checked` to measure both native CLIF profiles.
Each profile covers `none`, `speed`, and `speed_and_size`.
Checked rows use names such as `clif-checked-speed` and never share an ordinary baseline row.
The default remains `ordinary`.

Checked `compilation_ns` includes the IR verifier, allocation checker, and compilation-evidence capture.
This capture includes compiler hashing, generated CLIF, disassembly, and machine-code identity.
`execution_ns` measures native execution.
`evidence_ns` includes receipt validation and persistence outside those intervals.
These measurements do not isolate pure checker overhead or establish a performance gain.

Each checked sample retains requested and effective settings, stage results, and native execution agreement.
A runtime mismatch remains a failure after allocation acceptance.
Baseline comparison rejects absent or incompatible checked receipts.
Use [`validate clif-checker`](validation.md#checked-native-clif-compilation) for spill-pressure and damaged-allocation qualification.

Optional Rust candidates use `--rust-backend cg-clif`, `cg-gcc`, `ra-jit`, or `rustd`.
The GCC candidate also needs its backend, sysroot, and library options.
See [backend setup](workflows.md#select-optional-rust-backends).
Daemon candidates use optimization level zero.
Unavailable requested tools cause failure, not an automatic rustc replacement.

Each language uses the [same executable options](cli-reference.md#campaign-options) as ordinary campaigns.
Use `--compiler-matrix` to measure each requested C-family driver separately.
A lane without C or C++ rejects `--compiler-matrix`.
A lane without Rust rejects `--rust-backend` and a changed `--toolchain`.
A lane that does not run a selected language rejects that language's compiler option.
Both Kotlin modes use `java -Xint`, so these measurements exclude JVM JIT compilation.
Java compares interpreter-only and default JVM execution. It does not compare javac O0/O2 modes.
Source identities, compiler commands, optimization settings, and raw process output remain in worker evidence.

Bend, Rocq, and F* extraction use `run` and `replay`. The compiler benchmark does not measure extraction.



## Compare repeated Wasm workloads

`--wasm-invocations` measures repeated calls to one compiled module.
One invocation means one call to `generated(i64, i64)`, not one complete case.
Each sample traverses the input pairs in order and checks every result against the evaluator.
The invocation count must contain complete input cycles.

Use `--wasm-instance-policy retained-instance` to retain one instance for each sample.
Use `repeated-instantiation` to create one instance for each call.
Reports separate engine preparation, compilation, instantiation, execution, and evidence costs.
Cold samples create a new engine.
Warm samples retain one engine across warm-up and measured samples.
Both policies compile a new module for each sample.

```sh
./target/release/compiler-lab benchmark \
  --group compilers --lane wasm --sizes 3 --seeds 1 \
  --warmup 1 --samples 3 --cache cold,warm \
  --wasm-invocations 1160 --wasm-instance-policy retained-instance \
  --min-free-mib 128 --out runs/cost-calibration
./target/release/compiler-lab benchmark \
  --group compilers --lane wasm --sizes 3 --seeds 1 \
  --warmup 1 --samples 3 --cache cold,warm \
  --wasm-invocations 2320 --wasm-instance-policy retained-instance \
  --min-free-mib 128 --out runs/cost-observed
python3 extensions/cost_advisor/consume.py compare \
  --cranelift-report runs/cost-calibration/report.json \
  --observed-report runs/cost-observed/report.json \
  --seed 1 --size 3 --cache warm --invocations 2320 \
  --out runs/cost-comparison.json
```

The external advisor compares Cranelift and Winch rows with identical case, binary, tool, configuration, and lifetime identities.
It uses measured fixed costs and per-call costs, without assumed overhead subtraction.
It checks the resulting linear model against a second measured invocation count.
Raw sample ranges are not confidence intervals.
The advisor gives no recommendation when evidence is absent, configurations differ, sample ranges overlap, or the second measurement contradicts the model.

The executed 1160-call and 2320-call experiments cover both instance policies and cache scenarios.
The measured ranges contradict the linear model in the inspected comparisons.
Their result is `model_not_supported`, with no recommended compiler.
The status is `model_supported` when each backend has observed rows and each second measurement overlaps its predicted interval.
`crossover.status` then carries the measured range.
This result does not establish a production crossover or a speed increase.

## Interpret cache states

| Scenario | State boundary |
| --- | --- |
| `cold` | New worker, tool setup, and private target directory for each sample |
| `warm` | One worker and prepared state across warm-up and measured samples |
| `not_applicable` | Component rows such as generation and emission, which take no worker cache |

Both scenarios run by default.
Use `--cache cold` or `--cache warm` to select one.
These names do not describe physical disk caches.
The command does not clear OS caches, shared Cargo state, or Nix stores.

Warm Rust samples retain Cargo products and do not rewrite unchanged source.
C-family and other compiled-language samples compile again. JavaScript samples only execute.
Each compiler invocation invalidates its owned output before compilation.
An absent or invalid artifact cannot become a successful execution sample.

Wasm samples retain the engine but compile a new module.
Each Kotlin execution starts a new interpreter-only JVM, including warm samples.
Reports keep each backend and optimization level separate.

## Read reports

The output directory contains `report.json`, raw sample evidence, and command archives.
Each `rows` entry holds its backend, seed, size, cache state, and five interval distributions.
Reports include the commit identity, dirty state, executable hash, dependency lock hash, CPU, OS, toolchains, seeds, sizes, flags, and cache settings.
On Linux ARM, CPU identification can use the kernel's implementer, architecture, variant, part, and revision fields instead of a model name.

Samples separate setup, compilation, execution, evidence overhead, and total case time.
Setup includes source preparation and runtime initialization.
Wasm setup also includes instantiation.
Rust subprocess times use the process timer's millisecond resolution.
Other Rust preparation remains in evidence overhead.

Cold samples also retain complete worker wall time.
Warm worker wall time describes the complete batch, not each sample.
Warm-up samples remain in the report but do not enter latency distributions or throughput.

Component workloads report their latency in the `execution` interval.
The other intervals stay zero for those rows.

Distributions include minimum, p50, p90, p99, maximum, and mean latency per work unit.
Failed or incomplete workloads receive no successful latency distribution.
Inspect outcomes before you compare numeric results.

## Attach rustc self-profiles

The `self-profile` attachment records rustc query costs for one generated case.
It needs the pinned nightly and a pinned Measureme reader.

```sh
./target/debug/compiler-lab validate self-profile \
  --reader .tools/measureme-12.0.3/bin/summarize \
  --seed 1 --size 24 --optimization 2 \
  --out runs/self-profile
```

The command compiles the case twice at one optimization level.
The metadata cell emits no binary.
The link cell emits and runs a binary.

Each cell records an uninstrumented compile and a separate diagnostic compile.
The diagnostic compile uses `-Zself-profile` and an explicit event profile.
The command discovers the profile files, retains them, and runs the pinned reader.
The reader summary uses exclusive query self time.
The command does not sum inclusive time or call it wall time.

The link cell compares the uninstrumented and profiled program outputs.
The comparison reports entry and self-time deltas and the top labels that appear only in the link cell.
A changed program output fails the attachment.
The raw profiles, summaries, reader hash, toolchain identity, and commands stay in the output directory.

`--replay` verifies the retained case, source, profiles, summaries, reader, and toolchain.
It runs the reader again on each retained profile.
A changed profile, summary, or reader reports a failure.
A stable compiler or a missing reader reports `unsupported`.
A timeout or storage stop stays distinct.

The attachment is a diagnostic compilation-cost view.
It does not replace the scored benchmark row, qualify stable codegen, or prove a speedup.
The source pins the nightly `nightly-2026-10-19` and the reader `measureme-12.0.3`.
Only the host target is qualified.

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

`--baseline` needs a `report.json` file, not its directory.
The comparison reports percentage changes in median total latency for matching workloads.
Each comparison row under `comparison.rows` keeps `key`, `baseline_p50_ns`, `current_p50_ns`, `percent_change`, and `outcome`.
The top-level `rows` list keeps the workload outcomes, and its `outcome` names the result, such as `pass`, `fail`, or `timeout`. A row failure kind that every failing row shares stays at the top level.
A top-level row carries no percentage change. A row with no cause keeps no `detail` field.
A positive change means greater latency.

Different hosts, executable profiles, cache modes, or other measurement settings prevent numeric comparison.
Such a comparison stops with exit `1` and names the differing setting.
The report detail and `comparison.reasons` both name it.
An unmatched row has outcome `new_workload` or `missing_current_workload`.
A `different_workload`, `different_compilation`, `non_success`, or `incompatible_run` row has no percentage.

Each external compiler row checks the resolved path and BLAKE3 digest of the drivers it uses.
A Java or Kotlin row checks the compiler and the Java runtime. A Rust row checks rustc, Cargo, its launcher, and any selected Cargo plugin.
Version text, probe time, and unrelated tools do not identify the measured driver.
A wrapper digest identifies the wrapper file, not its tools or libraries.

If a driver differs, the row reports `different_compiler` instead of a percentage.
If either report lacks a valid path or digest, the row reports `missing_compiler_identity`.
The command exits with code `1` for either condition. Other rows with matching drivers can still report `compared` and a percentage.

Use `--allow-cross-compiler` with `--baseline` to compare different known drivers.
The comparison records the option in `comparison.allow_cross_compiler` and both identities in `comparison.drivers`.
An accepted cross-compiler row reports `compared_cross_compiler`. Both identities must exist, and all other measurement checks still apply.

## Compare nightly frontend jobs

The Rust runner accepts `--frontend-jobs N` only with a nightly toolchain.
It forwards `-Zunstable-options --jobs-frontend=N` through `CARGO_ENCODED_RUSTFLAGS`.
The default adds no flag.

```sh
for jobs in 1 2 4 8; do
  ./target/debug/compiler-lab benchmark \
    --lane rust --group compilers --sizes 24 --seeds 1 \
    --warmup 1 --samples 2 --iterations 10 --cache cold \
    --toolchain nightly-2026-11-14 --frontend-jobs "$jobs" \
    --out "runs/frontend-jobs-$jobs"
done
```

The report keeps the toolchain, `frontend_jobs`, and the ordinary compiler timings.
The command archive keeps the exact `CARGO_ENCODED_RUSTFLAGS` value.
The `-vv` build output names the rustc invocation with `--jobs-frontend=N`.
The configuration comparison treats a changed job count as incomparable.

The pilot uses one seed and one size.
It does not show whole-workspace or incremental behavior.
A single large crate can differ from a workspace.
The observed p50 values are not a speedup claim.
The [frontend jobs receipt](../validation/frontend-jobs/receipt.json) records one pilot and its repeat.

Run every arm on the same host and nightly.
Keep Cargo jobs, features, source, and codegen settings constant.
Retain every output directory, including slower and failed runs.

## Check a clean workspace under frontend job counts

```sh
python3 validation/frontend-jobs/workspace.py \
  --trials 3 --members 16 --jobs 1,2,4,8 \
  --out runs/workspace-jobs.json
```

The script writes a synthetic 16-member Cargo workspace.
Each trial uses a fresh target directory and the requested job count.
It records wall time, exit code, and whether the build names the flag.
The [workspace receipt](../validation/frontend-jobs/workspace-receipt.json) records one run.
The workspace is small and synthetic, so the times stay descriptive.

## Compare nightly incremental edits

```sh
./target/debug/compiler-lab validate incremental \
  --toolchain nightly-2026-11-14 --frontend-jobs 1,2,4,8 \
  --edits 3 --prepared-dependency --out runs/incremental
```

The command creates one project per frontend job count.
It builds the generated case once to create the incremental cache.
It appends one comment per edit and rebuilds.
A no-edit build follows the edits.

The report records the cold build, each edit build, and the no-edit control.
It records whether Cargo recompiled the crate, the source digest, and the output match.
It records whether the build output names `--jobs-frontend=N`.
The no-edit control must not recompile.
An edit that skips the rebuild fails the arm.

Every arm uses a fresh project and target directory.
The [incremental receipt](../validation/frontend-jobs/incremental-receipt.json) records two runs with three edits.
The toolchain, job count, edits, and source digest stay in `identity.json`.
The command runs one crate and comment-only edits.
It does not show whole-workspace behavior.
A pass is not a general incremental speedup claim.

The command prepares a path dependency.
The cold build compiles the dependency and the case.
The edit builds recompile the case and report the dependency as fresh.
The arm fails if the dependency compiles again after an edit.

One prepared-dependency pilot on this host with `nightly-2026-11-14` produced:

| Frontend jobs | Cold ms | Edit median ms | Edit CPU ratio (mean) | Edit unit peak MiB | No-edit ms | Flag observed |
| ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1 | 608 | 245 | 0.98 | 76.8 | 110 | yes |
| 2 | 269 | 239 | 1.00 | 81.1 | 111 | yes |
| 4 | 269 | 240 | 0.99 | 82.2 | 242 | yes |
| 8 | 547 | 458 | 0.84 | 83.9 | 222 | yes |

The eight-job arm was slower in this pilot.
The table is one run, not a statistical claim.
The edit peak is rustc's per-unit value, not process-tree RSS.
The command keeps every sample in `runs/incremental/report.json`.

The report records per-unit Cargo durations and peak memory.
Cargo writes the data through `--timings` and `-Z mem-stats`.
The cold prepared build lists the helper and case units.
The edit builds list the case unit.
The per-unit peak memory is rustc's reported peak for that unit.
It is not a process-tree measurement.
The incremental lane samples the process group every 10 ms.
It records the group peak RSS in each build sample.
Other commands leave the process-group peak absent.
The sampler adds `ps` child CPU time to the sampled run.
Each sample also records child user and system CPU milliseconds.
The report records their ratio to the build wall time.
The ratio is a coarse process-tree estimate, not a core-level measure.

The edit group peaks below come from a separate sampled run:

| Frontend jobs | Edit group peak MiB |
| ---: | ---: |
| 1 | 167.8 |
| 2 | 173.3 |
| 4 | 174.9 |
| 8 | 177.9 |

The clean timing table and the sampled group table come from separate runs.
The sampler's `ps` processes inflate child CPU accounting.
Use the clean timing table for timing.

## CI and measurement limits

The [benchmark workflow](../.github/workflows/benchmarks.yml) runs weekly and accepts manual requests.
It uses Linux and macOS hosts and retains raw reports for thirty days.
It does not add timing gates to correctness checks.

Host hardware, power state, background load, toolchain versions, and filesystem caches can change results.
Do not compare debug and release builds or interpret one smoke run as a statistical result.
Use the same workload and environment for baseline and candidate measurements.
For correctness evidence, use [compiler validation](validation.md) rather than timing alone.

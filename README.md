# compiler-lab

A differential compiler test CLI for Rust, CLIF, and WebAssembly.

The lab generates bounded integer programs and writes Rust, CLIF, and Wasm. Independent reference executions detect disagreements. Coverage guidance retains cases that reach new compiler code. Failure bundles preserve evidence, and reduction creates smaller examples of the same defect.

## Build

The project selects Rust 1.99.0 through `rust-toolchain.toml`. The toolchain includes `rust-src` for compiler daemons and LLVM tools for coverage.

### Devenv

Use devenv 2.4.0 with the pinned modules.

```sh
devenv shell
```

The shell supplies the pinned Rust toolchain, `cargo-llvm-cov`, `nixfmt`, a C compiler, and Git.

```sh
devenv tasks run lab:check
devenv tasks run lab:smoke
devenv test
```

`lab:check` checks Rust and Nix format, Clippy, and the complete unit suite. `lab:smoke` and `devenv test` compare Rust, CLIF, and Wasm results.

For automatic shell entry, run `direnv allow` after you inspect `.envrc`. The project uses the local `devenv direnvrc` integration.

### Flakes

```sh
nix develop
nix build
nix run . -- run --lane clif --cases 4
nix flake check
```

The default package is `compiler-lab`. The package build vendors dependencies from `Cargo.lock` and runs all unit tests. Package sources exclude local tools, caches, and run artifacts. The flake checks include format checks and an installed CLI smoke run.

The flake exposes AArch64 and x86-64 outputs for Linux and Darwin. Build and runtime checks cover macOS and Linux AArch64.

Both shell paths use `nix/dev-environment.nix` and the toolchain file. They keep Cargo and Rustup state in `.devenv/state`. They leave `~/.cargo` and `~/.rustup` unchanged. The shells clear compiler wrappers and host `LIBRARY_PATH`.

The shell also adds `.tools/bin` for optional daemon binaries. It does not download those binaries.

Fetch Cargo dependencies before an offline development build:

```sh
cargo fetch --locked
cargo build --locked --offline
```

Both input files use fixed Git revisions. Keep `flake.lock` and `devenv.lock` with the source. To format Nix files, use `nix fmt flake.nix devenv.nix nix/*.nix`.

### Without Nix

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked
```

Native execution and process timeout control need Unix. This implementation uses Cranelift 0.137.0. The recorded smoke runs used macOS AArch64.

## Compare compiler results

```sh
./target/debug/compiler-lab run \
  --lane both \
  --cases 32 \
  --seed 1 \
  --size 24 \
  --out runs/comparison
```

The output directory must not exist. Without `--out`, the tool creates a unique directory under `runs/`.

| Lane | Reference | Candidates |
| --- | --- | --- |
| `clif` | Cranelift interpreter, checked against the integer model | Native Cranelift at `none`, `speed`, and `speed_and_size` |
| `rust` | rustc O0, checked against the integer model | rustc O2 and selected daemon or codegen backends. |
| `both` | Rust and CLIF references | Rust and CLIF candidates. |
| `wasm` | Integer model | Wasmtime Cranelift and Winch. |
| `all` | All references | Rust, CLIF, and Wasm candidates. |

Each case has 116 inputs. These include zero, integer limits, shift boundaries, bit patterns, and seeded random values. `--size` selects 3 through 256 scalar, branch, or loop steps. Loops execute at most 32 iterations.

The generator uses explicit integer wrap semantics and masked shifts. Branch merge parameters and loop parameters preserve SSA validity. The final return value consumes the accumulator. Rust inputs pass through rustc before any daemon candidate executes.

`--timeout-ms` sets the limit for each process. The default is 10 seconds. Use a larger value for cold compiler builds.

### Optional daemon candidates

Install the binaries from the [ra-jit releases](https://github.com/indexable-inc/ra-jit/releases) and [rustd releases](https://github.com/DioxusLabs/rustd/releases). Keep each Cargo plugin beside its companion executables.

The local development tools reside in `.tools/bin`. Add that directory to `PATH` to use them:

```sh
export PATH="$PWD/.tools/bin:$HOME/.cargo/bin:$PATH"
./target/debug/compiler-lab run \
  --lane rust \
  --rust-backend ra-jit \
  --rust-backend rustd \
  --cases 8 \
  --timeout-ms 30000 \
  --out runs/daemons
```

The lab keeps a stable Cargo workspace for each compiler and optimization level. Later cases change the source in that workspace. Reference builds use the selected rustc directly, without compiler wrappers. The lab does not change global Cargo configuration.

A successful build alone does not prove daemon execution. The adapters need a backend-specific build marker. They preserve command output and daemon status as evidence. Missing daemon tools produce `unavailable`, not a skipped pass.

A cold ra-jit build can use Cargo while its worker loads. The lab records that result as `unverified`, even when outputs agree. Later edit cases can use the ready daemon. An unverified result does not establish a compiler defect.

Daemon processes can remain alive until their idle timeout. The lab does not stop global daemons that other programs can use.

### Rust Cranelift backend

The `cg-clif` candidate uses the Cranelift preview component from the selected nightly. Both optimization levels run against a matched LLVM reference.

```sh
nix develop .#codegen --command cargo run --locked -- run \
  --lane rust \
  --rust-backend cg-clif \
  --toolchain nightly-2026-10-19 \
  --cases 8 \
  --timeout-ms 30000 \
  --out runs/cg-clif
```

The codegen shell supplies the pinned nightly and its preview component. The adapter records backend, rustc, and sysroot file hashes. A missing preview component produces `unavailable`, not a substitute compiler.

### Rust GCC backend

GCC needs its backend library, a matching sysroot, and patched libgccjit. The `gcc` development shell supplies all three on Linux.

```sh
nix develop .#gcc
cargo run --locked -- run \
  --lane rust \
  --rust-backend cg-gcc \
  --toolchain nightly-2026-10-19 \
  --gcc-backend "$COMPILER_LAB_GCC_BACKEND" \
  --gcc-sysroot "$COMPILER_LAB_GCC_SYSROOT" \
  --gcc-library "$COMPILER_LAB_GCC_LIBRARY" \
  --cases 8 \
  --timeout-ms 120000 \
  --out runs/cg-gcc
```

The Nix sysroot build uses GCC for the standard library. GCC runs at O0 and O2 against the integer model and the matched LLVM reference.

Command archives preserve the exact backend, libgccjit, sysroot files, target, compiler version, and flags. The adapter rejects missing files and does not use another compiler.

### WebAssembly backends

`--lane wasm` compares Wasmtime Cranelift and Winch with the integer model. Both workers compile the same generated Core Wasm module. Workers run in separate processes with the selected timeout.

```sh
cargo run --locked -- run \
  --lane wasm \
  --cases 8 \
  --out runs/wasm
```

`--lane all` also selects the Rust and direct CLIF lanes. Bundles preserve `case.wasm`, the Wasmtime version, explicit strategy, and module hash.

## Test compiler-lab itself

From the development shell, compile this tool through its own compiler adapters:

```sh
cargo run --locked -- self-test \
  --manifest-path Cargo.toml \
  --rust-backend ra-jit \
  --rust-backend rustd \
  --cases 8 \
  --timeout-ms 180000 \
  --out runs/self-check
```

Without `--rust-backend`, the command compares rustc optimization levels 0 and 2. The default probe uses eight programs with 116 inputs each.

The command preserves the manifest, lock file, toolchain file, and Rust sources under `source/`. It builds that snapshot into separate compiler target directories. Each compiled binary then executes the same deterministic probe.

The probe tests generation, JSON replay, the integer model, direct Cranelift, both Wasmtime strategies, and generated Rust execution. It also tests nested panic recovery, thread panic recovery, and an uncaught panic. Destructors must execute in order, and each process must return the expected status. Complete semantic results must match the successful rustc O0 reference. Missing tools, unverified compilers, timeouts, and failed references cannot pass.

ra-jit receives a separate preparation build and a bounded workspace-readiness wait. The comparison build does not count the Cargo preparation as daemon evidence. Compiler dependencies can still use rustc. These observations do not establish independent compilation of every linked function.

`config.json` preserves the request. `report.json` contains compiler output, evidence, and decoded probe results. Available daemon worker logs reside in the per-command archives under `rust-workspaces/`. Those logs retain diagnostics that the Cargo plugin does not return.

The run at `runs/self-test-panics-verified/report.json` passed all four compiler configurations. Each binary passed eight numeric programs and all three panic scenarios. Both daemon worker logs still contain compact-unwind warnings. These scenarios do not prove complete stack-unwind or ABI correctness.

The timing fields are not benchmark results. ra-jit can compile during preparation and reuse its function store. The storage controls below apply to each self-test run.

`cg-clif` and `cg-gcc` compile self-tests with `panic=abort`. Their probes list all three panic scenarios in `unsupported_panics`. Successful numeric comparisons set `numeric_accepted: true`, but the request outcome remains `unsupported`. The complete self-test returns code `1` and keeps `passed: false`.

`self-test` reports use schema 4. `self-probe` reports use schema 3. Earlier probe schemas cannot satisfy the Wasm and panic acceptance rules.

## Generate and replay a case

```sh
./target/debug/compiler-lab generate \
  --seed 42 \
  --size 24 \
  --out runs/case-42

./target/debug/compiler-lab replay \
  runs/case-42 \
  --out runs/replay-42
```

Generated bundles select the CLIF lane. Failure bundles retain the lane, toolchain, selected Rust candidates, GCC paths, and timeout. Replay records current compiler identities in a new output directory. It leaves the original bundle unchanged.

A bundle contains:

```text
case.json      Serialized steps and inputs
case.rs        Complete Rust executable source
case.clif      Cranelift function source
case.wasm      Core WebAssembly module
config.json    Compiler selection and process timeout
report.json    Observations, when execution occurs
```

`campaign.json` records each completed case. Failed cases also appear under `failures/`. Rust workspaces preserve source snapshots and per-command evidence under `work/rust-workspaces/`.

The report distinguishes mismatches, reference disagreements, compiler failures, execution failures, timeouts, unavailable tools, and unverified compilers. These observations identify test failures, not confirmed compiler bugs. Failure groups use the backend, outcome, phase, and exit code. They are not unique-bug counts.

Exit codes:

| Code | Meaning |
| --- | --- |
| `0` | Command succeeds. Reduction preserves the selected failure. |
| `1` | A comparison, coverage, reduction, or storage check fails. |
| `2` | Invalid arguments, configuration, case data, or another command error |

## Reduce a failed case

Select a saved failure bundle from a campaign:

```sh
./target/debug/compiler-lab reduce \
  runs/comparison/failures/case-000000-seed-1 \
  --max-evaluations 128 \
  --out runs/reduced-case
```

The command reproduces the selected defect before it accepts any change. It removes input rows and step chunks, then simplifies constants, branches, and loops. Each accepted change must preserve the compiler, phase, failure type, and valid reference results.

`original/` preserves the input bundle. The output directory contains a normal replay bundle and `reduction.json`. The reduction report records every evaluation, accepted change, diagnostic, and final reproduction.

The evaluation limit includes reproduction checks. A limit of one only rechecks the original case. A complete search proves a local minimum for the listed transformations, not a global minimum.

Supported targets include verified mismatches and numeric exit failures. Compiler failures need a verified panic diagnostic. The command rejects reference defects, environment failures, unavailable tools, unverified compilers, timeouts, invalid output, and signal exits.

Reduction success means that the selected failure still occurs. The command does not fix the compiler. Replay the output bundle to repeat the reduced failure.

## Collect compiler coverage

The Nix shells supply `cargo-llvm-cov`. Outside those shells, install it locally:

```sh
cargo install cargo-llvm-cov --version 0.9.1 --locked --root .tools
```

Then execute an instrumented CLIF campaign:

```sh
./target/debug/compiler-lab coverage \
  --manifest-path Cargo.toml \
  --cases 32 \
  --seed 1 \
  --out runs/compiler-coverage
```

The command uses `cargo llvm-cov run --dep-coverage cranelift-codegen`. It instruments the compiler, not the generated program. Worker processes execute the instrumented Cranelift code. The command creates raw LLVM coverage JSON, a compact summary, command evidence, and the campaign report.

Coverage builds use a private `.build` directory inside the run, then remove it after execution. The command retains report files and needs cached dependencies because it uses `--locked --offline`. A normal `cargo build --locked` prepares those dependencies.

These reports measure LLVM-instrumented Rust source regions, not ISLE rule coverage. The `coverage` command reports a fixed campaign. Use `guided` to select cases from live coverage feedback.

## Guide case selection with coverage

From the development shell, start a guided CLIF campaign:

```sh
./target/debug/compiler-lab guided \
  --manifest-path Cargo.toml \
  --cases 32 \
  --seed 1 \
  --size 24 \
  --max-reduction-evaluations 128 \
  --out runs/guided
```

The command uses one instrumented binary and preserves it with the run. Isolated workers return numeric LLVM counters through process pipes. The controller combines counts before it evaluates source regions.


The first successful case establishes the baseline. A later case enters `corpus/` only if it passes and reaches new compiler source region entries. Higher hit counts do not count as new coverage.

One trial in each group of four uses a fresh generated case. When retained cases exist, the other trials change them. Changes affect integer operations, constants, branches, loops, inputs, and step order.

`guided.json` uses schema 4 and records each trial, its parent, coverage gain, acceptance result, and measured costs. Successful trials discard temporary feedback after the command preserves useful replay bundles under `corpus/`. `region-entries.json` records the union of accepted source entries.


Failed cases remain under `failures/` and never enter the retained corpus. Supported defects trigger automatic reduction under the failure bundle's `reduced/` directory. The guided command still returns failure after successful reduction.

The metric counts executed, non-gap source region entries by filename, line, and column. It does not count branch edges or ISLE rules. Guided selection currently covers native Cranelift compilation of the existing bounded integer case language.

### Fast source coverage

The controller decodes coverage mappings once per binary. It stores a checksum-protected cache under `instrumentation/`, with the binary BLAKE3 hash and profile version in its filename. Dense region IDs and bitsets control case selection.

Workers return counter values, not counter hit bits. The evaluator preserves subtraction expressions, macro expansions, skipped and gap regions, and generic instantiation counts.

The controller sets `LLVM_PROFILE_FILE=/dev/null` before execution. Workers also disable the LLVM exit-time writer. The case path creates no raw profiles and runs neither `llvm-profdata merge` nor `llvm-cov export`.

The reader supports mapping version 6 and profile ABI 11 in little-endian, 64-bit Mach-O and ELF images. It rejects other versions, MC/DC mappings, profile variants, uniform counters, offload counters, and continuous-profile mode. These limits cover the pinned Rust 1.99.0 and LLVM 23.1.1 build.

A directory filter produces package-relative source filenames. LLVM comparisons use the same coordinate convention and compare complete entry sets.

Retained cases include `feedback.bin`, which binds its bitset to the mapping cache. Use the `coverage` command for complete LLVM reports and independent comparisons. This engine replaces guided feedback, not every `llvm-cov` feature.

### Reuse instrumented builds

`guided` reuses instrumented executables and mappings across campaigns. Its default cache is `.devenv/state/coverage-cache`. Each run receives independent copies, so cache eviction cannot remove run evidence.

| Option | Default | Function |
| --- | --- | --- |
| `--build-cache PATH` | `.devenv/state/coverage-cache` | Select the shared cache directory. |
| `--max-cache-mib N` | 512 MiB | Limit logical cache bytes. |

The cache uses the run minimum free-space limit. Filesystem locks protect concurrent builds and atomic publication. Cache limits remain separate from run limits.

The BLAKE3 key covers package contents, dependency sources, manifests, lock files, Cargo configuration, toolchains, target, tools, and compiler environment settings. The build removes the temporary `NIX_BUILD_TOP` value. Runs, targets, tool state, and cache directories do not enter package content scans.

Cold builds use `cargo-llvm-cov`. The controller checks inputs again before publication and rejects a build if its inputs change. Reuse needs valid executable and mapping checksums. A corrupt entry needs a real rebuild, not a fallback result.

`instrumentation/build-inputs.json` preserves input provenance with environment value hashes. `instrumentation/build-cache.json` records `hit`, `miss`, or `corrupt`, plus publication state and executable identity. Application hashes use BLAKE3. LLVM name references retain MD5 because LLVM defines that format.

### Complete campaign costs

`timing.json` records command time, generation, replay, feedback decode, region evaluation, feedback writes, and report writes. `instrumentation/preparation.json` separates input scans, lookup, compilation, mapping, and installation costs. `guided.json` preserves these measurements and per-trial intervals.

Counter measurements separate engine execution, capture, JSON encode, JSON decode, and numeric merge. Capture includes profile layout and writer setup. Encode intervals exclude timing fields. Replay includes child process overhead, so counter intervals are parts of replay, not extra costs.

The macOS AArch64 check used separate Nix shell invocations and one shared cache. Each row below represents one observed run, not a statistical benchmark.

| Campaign | Cases | External wall time | Compilation |
| --- | ---: | ---: | ---: |
| Cold cache | 16 | 95.9 s | 47.0 s |
| Warm cache | 16 | 32.8 s | 0 s |
| Warm bounded campaign | 1,000 | 245.8 s | 0 s |

Cold and warm runs used the same key and executable hash. The larger run retained five cases and reached 11,519 source entries, with a baseline of 11,219. All five cases matched Cranelift 0.136.0 and 0.137.0 across 580 inputs per interpreter or native mode.

| Coverage stage | Total for 1,000 cases |
| --- | ---: |
| Worker and parent counter capture | 23.6 s |
| Counter JSON encode and decode | 31.2 s |
| Numeric counter merge | 8.3 s |
| Source-entry evaluation | 2.0 s |

JSON did not dominate the measured run, so the protocol remains unchanged. Replay includes these costs and child process overhead. Input scans, cache checks, reporting, and other command work also contribute to total time.


### Measured feedback cost

The earlier feedback-only comparison used the same instrumented binary and four retained cases on macOS AArch64. Each case received one warmup and five measured runs. Measurements exclude the build, cache creation, and LLVM JSON decoding.

| Path | Median time per case | Feedback artifact bytes |
| --- | ---: | ---: |
| Direct counters and Rust source entries | 159.1 ms | 5,769 |
| LLVM replay, merge, and export | 207.9 ms | 2,639,449 |

The observed time ratio was 1.31. The entry sets matched exactly for all four cases and six branch, macro, generic, and loop fixture inputs.

### Exact LLVM parity checks

The Nix checks compare live counter entries with LLVM exports from snapshots and raw profiles. They exercise four isolated-worker cases and six branch, macro, generic, and loop fixture inputs.

```sh
nix build .#checks.aarch64-darwin.coverage-parity --no-link --print-out-paths
nix build .#checks.aarch64-linux.coverage-parity --no-link --print-out-paths
```

The Linux command needs a configured native Linux worker. Successful outputs preserve instrumented images, profiles, snapshots, entry sets, commands, and comparison reports.



## Control run storage

`guided`, `coverage`, and `self-test` accept two storage options:

| Option | Default | Limit |
| --- | --- | --- |
| `--max-storage-mib` | 2048 MiB | Logical file bytes inside one run directory |
| `--min-free-mib` | 1024 MiB | Available space on the run filesystem |

For a bounded campaign from the development shell:

```sh
./target/debug/compiler-lab guided \
  --cases 128 \
  --seed 1 \
  --size 24 \
  --max-storage-mib 2048 \
  --min-free-mib 1024 \
  --out runs/bounded-guided
```

The maximum counts regular-file lengths, not allocated disk blocks. Symbolic links do not add bytes from their targets. Global Cargo caches, Nix builds, and daemon stores remain outside the run-size count.

The guard checks before a child starts, during execution, and after exit. It checks active commands about every 100 milliseconds. A limit failure signals the child process group once and returns exit code `1`. These checks do not enforce a disk quota. A child can exceed a limit between checks.

| Command | Removed data | Preserved data |
| --- | --- | --- |
| `guided` | Successful trial directories and temporary build. | Cases, failures, command evidence, mapping cache, and instrumented executable. |
| `coverage` | The private `.build` directory | Coverage JSON, summary, campaign report, command evidence, and `storage.json` |
| `self-test` | Owned compiler and probe build targets after each result | Source snapshot, reports, worker logs, and compiled executables |

Cleanup rejects paths outside the run and symbolic links in the target path. Cleanup errors remain in reports and prevent success. Cleanup does not delete retained cases or failure bundles.

`guided.json` records `storage_limits`, `storage_usage`, `storage_limited`, `stop_reason`, and each trial's `artifacts_removed` state. `coverage` records storage use and build cleanup in `storage.json`.

Self-test report schema 4 includes storage limits and per-compiler cleanup results. A storage stop marks each pending compiler request `storage_limit`. A complete report can still contain failed requests.


A storage stop is a resource failure, not a compiler defect. Failure reduction cannot accept it as the original defect.

## Check a compiler update

The recorded comparison uses `cranelift-codegen` 0.136.0 and 0.137.0 with separate lock files. Both versions replay the same retained bundles from `runs/storage-guided-128/corpus/`. The baseline snapshot changes the six direct Cranelift dependency pins.

`runs/compiler-upgrade-0.136-to-0.137/comparison.json` records resolved compiler packages, lock hashes, binary hashes, and per-case reports. Both executable versions remain in that directory.

To repeat the comparison with new output directories:

```sh
set -eu
for version in 0.136.0 0.137.0
do
  for bundle in runs/storage-guided-128/corpus/case-*
  do
    "runs/compiler-upgrade-0.136-to-0.137/compiler-lab-$version" replay \
      "$bundle" \
      --out "runs/recheck-$version/$(basename "$bundle")"
  done
done
```

Compare complete result vectors with the integer model and between releases. Source coordinates can change between releases, so source-entry counts are not directly comparable. This check covers retained integer programs on the host ISA, not all possible programs or daemon compiler updates.

## Verification

```sh
cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
```

`runs/` preserves current smoke evidence and results from earlier source revisions:

| Check | Observed result |
| --- | --- |
| Unit tests | 125 passed on macOS AArch64. The earlier 100-test suite also passed on Linux AArch64. |
| `smoke-core` | 16 cases passed across six reference and candidate modes |
| `smoke-both` | rustd verified eight cases. ra-jit verified seven cases. Its cold Cargo build remained unverified. |
| `boundary-replay` | Maximum seed and 256-step case passed |
| `timeout-smoke` and `timeout-replay` | Timeout failures preserved and replayed. The campaign continued to its second case. |
| `missing-daemon-smoke` | Both rustc modes passed. The absent daemon produced `unavailable`. |
| `coverage-smoke` | 10,919 of 41,954 compiler regions executed |
| `self-dogfood-final` | All four compiler configurations matched across eight programs and 928 inputs each. |
| `self-test-missing-toolchain` and `self-test-timeout` | Every requested compiler received an explicit failure result. |
| `guided-verified` | Sixteen cases passed, with two retained bundles and eight new compiler source region entries. |
| `reducer-fault-reduced` | An injected mismatch reduced from four steps and three inputs to one step and one input. |
| `guided-fault-smoke` | A guided injected failure triggered reduction from 116 inputs and three steps to one input and one step. |
| `reducer-verified-refusal` | The normal compiler rejected a saved failure that no longer reproduced. |
| `self-test-panics-verified` | All four compiler builds passed eight numeric programs and three panic scenarios each. |
| `storage-guided-128` | 128 cases passed, four retained, and source entries increased from 11,219 to 11,517, with about 30 MiB of retained data. |
| `compiler-upgrade-0.136-to-0.137` | Both releases matched four retained cases with 464 inputs per interpreter or native mode. |
| `storage-self-test` | rustc O0, rustc O2, ra-jit, and rustd passed one 116-input program and three panic scenarios each, then removed their build targets. |
| `storage-self-test/retained-executable-smoke.json` | All four archived executables produced expected results after target cleanup. |
| `coverage-storage-success` | Coverage reports remained available after temporary build removal. |
| `storage-failure-retention` | A 1 ms deadline caused a timeout and preserved the case, report, profiles, and LLVM export. |
| `guided-free-stop`, `coverage-free-stop`, and `self-test-free-stop` | Each command returned code 1 at a forced free-space limit and preserved an explicit report. |
| `storage-packaged-size-stop` | The packaged CLI stopped at a 1 MiB run limit and removed the temporary build. |
| `storage-nix-checks.json` | Native package, format, and installed CLI smoke checks passed on macOS AArch64. |
| `three-backends-cg-clif-smoke` | Eight cases passed with cg-clif and matched LLVM at O0 and O2. |
| `three-backends-wasm-smoke` | Eight cases passed with both Wasmtime strategies. |
| `three-backends-gcc-verified` | Two cases passed with GCC and matched LLVM at O0 and O2 on Linux AArch64. |
| `three-backends-final-all` | Four cases passed across ten compiler and reference configurations. |
| `three-backends-cg-clif-self-test` | Numeric comparisons passed, with explicit unsupported panic checks and no complete self-test pass. |
| `three-backends-storage-stop` | A 1 MiB run limit stopped the compiler process group and preserved a resource-failure report. |
| `three-backends-packaged-wasm-boundary` | Maximum seed and 256 steps passed through both Wasmtime strategies in the packaged CLI. |
| `three-backends-verification.json` | Clippy, devenv smoke, macOS package checks, and the Linux GCC check passed. |
| `fast-coverage-guided` | Sixteen cases passed with two retained cases and eight new source entries. |
| `fast-coverage-proof/retained-case-parity.json` | Exact LLVM entry-set agreement for four retained cases. |
| `fast-coverage-proof/fixture-parity.json` | Exact LLVM entry-set agreement across six branch, macro, generic, and loop inputs. |
| `fast-coverage-llvm-report` | The complete LLVM report command passed and removed its temporary build. |
| `fast-coverage-boundary-replay` | Maximum seed and 256 steps passed through all four CLIF modes with direct feedback. |
| `fast-coverage-storage-stop` | A forced run-size limit preserved a resource-failure report. |
| `fast-coverage-verification.json` | All-lane CLI, unsupported collection, Clippy, and native Nix package checks passed. |
| `build-reuse-verification.json` | Shared cache, timing, compiler upgrade, exact LLVM parity, Clippy, and native package checks passed. |

The reduction smoke tests used isolated injected faults, not discovered compiler bugs. Verification removed those temporary sources and executables after it recorded the results. Reports and source snapshots remain available, but verification removed completed per-run build caches.

Native execution covers the host ISA only. The generated case language contains scalar integer operations, branches, and bounded loops. Generated-case campaigns do not accept arbitrary CLIF or Rust source. The self-test accepts this tool's source checkout. This tool does not reproduce the complete CLIR research framework.

## Sources

- [CLIR paper](https://arxiv.org/html/2606.26977): SSA structure, live data dependencies, and differential compiler tests.
- [Cranelift](https://cranelift.dev/): IR construction, interpretation, and native compilation.
- [ra-jit](https://github.com/indexable-inc/ra-jit): Rust compiler daemon adapter.
- [rustd](https://github.com/DioxusLabs/rustd): Rust compiler daemon adapter.
- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov): Compiler instrumentation and coverage export.
- [llvm-cov](https://llvm.org/docs/CommandGuide/llvm-cov.html): Source-based coverage report format.
- [rustc_codegen_cranelift](https://github.com/rust-lang/rustc_codegen_cranelift): Rust MIR through Cranelift.
- [rustc_codegen_gcc](https://github.com/rust-lang/rustc_codegen_gcc): Rust MIR through GCC and libgccjit.
- [Wasmtime](https://docs.wasmtime.dev/): Explicit Cranelift and Winch strategies for Core Wasm.

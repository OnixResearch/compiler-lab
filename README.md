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
devenv tasks run lab:protocols
devenv test
```

`lab:check` checks Rust and Nix format, Clippy, unit tests, and native protocols.
`lab:protocols` checks all three protocol commands and real compiler executions with lifecycle traces.
Each protocol run retains evidence under a unique `runs/protocols.*` directory.
`lab:smoke` and `devenv test` compare Rust, CLIF, and Wasm results.
`devenv test` also runs the protocol suite.

The protocol CI workflow covers Linux and Darwin on source changes.
Daily and manual runs also check three actors with two keys, then two actors with three keys.
Each larger-bound command allows 120 seconds per worker, 1 GiB of run storage, and a 128 MiB free-space floor.
CI retains protocol evidence for fourteen days, including failed runs.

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

## Reproducible benchmarks

The benchmark command measures fixed seeds and case sizes without compiler-semantic changes.
Use the pinned shell and keep the executable profile constant between runs.

```sh
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab benchmark \
  --sizes 3 --seeds 1 --warmup 1 --samples 2 --iterations 10 \
  --min-free-mib 128 --out runs/benchmark-smoke
```

For performance measurements, build with `cargo build --release --locked` and use `target/release/compiler-lab`.
The default workload uses sizes 3, 24, and 96 with seeds 1 and 17.
It retains two warm-up samples and ten measured samples for each workload.
Use `--group components` or `--group compilers` for separate campaigns.
Use `--lane rust`, `clif`, `c`, or `wasm` to select compiler lanes.

| Workload | Measurement |
| --- | --- |
| Generation | Deterministic case generation, including input pairs |
| Reference | The shared evaluator over every input pair |
| Emission | Separate Rust, CLIF, C, and Core Wasm emission |
| Rust | Cargo build and execution at optimization levels 0 and 2 |
| CLIF | Native compilation and execution at `none`, `speed`, and `speed_and_size` |
| C | Compilation and execution at optimization levels 0 and 2 |
| Wasm | Separate Wasmtime Cranelift and Winch compilation and execution |

Components use `Instant` wall time and `black_box` inputs and outputs.
Each component sample repeats `--iterations` operations.
Reference throughput counts input pairs. Other workloads count cases.
Every compiler sample checks its outputs against the reference evaluator.

| Cache scenario | State boundary |
| --- | --- |
| `cold` | A new worker, tool setup, and private target directory for every sample |
| `warm` | One worker and prepared state across warm-up and measured samples |

These names do not describe physical disk caches.
The command does not clear OS caches, shared Cargo state, or Nix stores.
Warm Rust runs retain Cargo products and do not rewrite unchanged source.
C and CLIF recompile. Wasm retains its engine but compiles a new module.
All backend and optimization results remain separate.

Raw samples separate setup, compilation, execution, harness evidence overhead, and total case time.
Setup includes source preparation and runtime initialization.
Wasm setup also includes instantiation.
Rust subprocess phase times use the existing millisecond process timer.
The report records that resolution.
Rust backend preparation outside those subprocesses remains in harness overhead.

Cold samples also retain complete worker wall time.
Warm worker wall time belongs to its complete batch, not each sample.
Reports retain warm-up samples but exclude them from latency distributions and throughput.
Distributions include minimum, p50, p90, p99, maximum, and mean latency per work unit.
Failed or incomplete workloads receive no successful latency distribution.

The report records the commit, dirty state, executable hash, dependency lock hash, CPU, OS, toolchain identities, seeds, sizes, flags, and cache settings.
Use the same command with `--baseline runs/benchmark-smoke/report.json` and a new output directory to compare a candidate.
The comparison reports percentage changes in median total latency for matching workloads.
Positive changes mean greater latency.
Incompatible host, profile, or measurement settings prevent numeric comparison.
New, missing, failed, and changed workloads remain explicit.

Optional Rust candidates use `--rust-backend cg-clif`, `cg-gcc`, `ra-jit`, or `rustd`.
Use the existing GCC backend, sysroot, and library options for `cg-gcc`.
Unavailable requested tools cause non-success. The command does not replace them with rustc.
Daemon candidates use optimization level zero.

The manual and weekly `Reproducible benchmarks` workflow retains raw reports for thirty days.
It does not add timing gates to correctness checks.
Different hosts, power states, background load, toolchain versions, and filesystem caches can change results.
The local debug smoke verifies the measurement path, not a published performance baseline.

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
| `c` | C at O0, checked against the integer model | The same C source at O2. |
| `all` | All references | Rust, CLIF, C, and Wasm candidates. |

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

`--lane all` also selects the Rust, C, and direct CLIF lanes. Bundles preserve `case.wasm`, the Wasmtime version, explicit strategy, and module hash.

### C differential lane

`--lane c` emits equivalent C from the case generator. It compiles the same source at O0 and O2 with `--c-compiler`. The default compiler is `cc`.

```sh
./target/debug/compiler-lab run \
  --lane c \
  --cases 8 \
  --out runs/c-lane
```

The O0 program must match the integer model. The O2 program must match the O0 values. A missing compiler produces `unavailable`. Compile and execution failures remain observations, and they do not abort the campaign.

The C source uses explicit unsigned arithmetic, masked shifts, and a rotate helper. Bundles preserve `case.c`. The lane does not use a proof backend.

## Validate compiler correctness

`validate` checks explicit compiler properties. Each subcommand creates a new output directory. The directory contains `request.json`, `report.json`, compiler identities, toolchain identities, storage records, and command archives.

```sh
devenv shell -- cargo run --locked -- validate mir \
  --toolchain nightly-2026-10-19 \
  --compare-executables \
  --out runs/validation-mir
```

The output directory must not exist. Exit code `0` means that every requested check passed. Exit code `1` means that a check failed, was unverified, or found an unavailable tool. Exit code `2` means invalid arguments or a command error.

| Command | Observation |
| --- | --- |
| `revisions` | Compile and execute ordered source revisions with clean and retained compiler state. |
| `cache-protocol` | Check compiler-cache decisions, concurrent build-cache operations, native schedules, and recorded revision events. |
| `mir` | Emit MIR, run `-Zvalidate-mir`, and compare optimized MIR execution. |
| `conformance` | Execute fixed semantic fixtures or a pinned upstream test suite. |
| `regression` | Export or repeat a saved failure with its exact predicate. |
| `corpus` | Compare check, build, and test outcomes for pinned projects. |
| `build-system` | Compare optional build systems with direct Cargo products and explicit expected results. |
| `debugger` | Inspect breakpoints, local values, and stack frames through LLDB. |
| `source-fuzz` | Compile syntax-aware mutations of an explicit Rust corpus. |
| `memory` | Check validity with Miri or AddressSanitizer before native comparison. |
| `kani` | Check bounded symbolic properties of the shared integer helpers. |
| `terrane` | Check pinned Terrane-local proofs and compare six arithmetic operations with the lab. |
| `target` | Compile and execute a target through a named runner. |
| `matrix` | Run selected checks for rustc, cg-clif, and cg-gcc. |
| `pipeline` | Compare the Charon and Eurydice C pipeline with rustc. |
| `snapshots` | Capture rustc MIR, Charon LLBC, or Verus VIR snapshots. Compare snapshots by function. |
| `tools` | Record identities for reused Charon, Eurydice, Scylla, Verus, Vermilion, Lean, Lake, and Z3 tools. |
| `ecosystem` | Drive Vermilion verdicts, verus-spec-check harnesses, or a Verus corpus. |
| `provenance` | Record per-function VIR and LLBC fingerprints. Attribute drift to one front end. |
| `oracle-matrix` | Ask runtime, Verus, and Lean about each generated mutant. |
| `repair` | Run external proof repair and recheck each candidate. |
| `assembly-proof` | Check finalized AArch64 CLIF bytes through a pinned ISA model and a fresh HOL kernel. |
| `statement-audit` | Audit frozen formal statements with isolated SemantEq without a change to repair acceptance. |
| `lifecycle` | Check finite process lifecycle models and observed traces with native Rust. |
| `isolation` | Check installed filesystem and network restrictions with native Rust probes. |
| `repair-protocol` | Check repair acceptance models and recorded verifier events with native Rust. |

A missing optional tool produces `unavailable`. The command does not use a substitute tool. An `unverified` result does not establish a compiler defect.

### Checked compiler process traces

Add `--check-lifecycle` to a validation command to check captured process events against the existing lifecycle model:

```sh
./target/debug/compiler-lab validate revisions \
  --check-lifecycle --out runs/checked-revisions --min-free-mib 128
```

The option covers `Session` command captures, including compiler identity probes and compiler executions.
It does not add exhaustive state exploration to each subprocess.
Calls without the option retain the static, allocation-free `NoTrace` path.

Each command archive gains `lifecycle-trace.json` and `lifecycle-check.json`.
The check binds the trace, command, process result, and compiled checker identity with BLAKE3 hashes.
`lifecycle/checker.json` retains source snapshots and the executable identity.
Runtime traces use the existing schema 1 event format and the 256-event limit.

An invalid terminal trace stops the command as a harness error.
A spawn or OS error retains its original classification and an explicit incomplete trace.
A valid trace cannot change a process failure, timeout, or storage stop into success.
These records establish observed finite-trace conformance, not proof of all native executions.


### Rust process lifecycle checks

`lifecycle` uses pinned [Stateright](https://github.com/stateright/stateright) to check a finite Rust model.
The checker and child-process scenarios run as native Rust processes.
This lane needs no Java runtime or external model checker.
Each check retains timeout, storage, and command evidence.

```sh
devenv shell -- ./target/debug/compiler-lab validate lifecycle \
  --out runs/lifecycle --min-free-mib 64
```

The command checks stdout capture and redirection, with and without a storage budget.
It executes native Rust scenarios and validates their recorded event order.
Normal process calls use a static no-op recorder.
The trace path records actual EOF, exit-status collection, stop, cleanup, and return events.

| Property | Checked rule |
| --- | --- |
| `TypeOK` | State fields stay within declared finite domains. |
| `AtMostOneSignal` | The runner requests process-group termination at most once. |
| `ReapedBeforeResult` | The runner collects each spawned child's exit status before result selection. |
| `StoragePrecedence` | An observed storage failure overrides success, failure, or timeout. |
| `ResultMeaningful` | The result agrees with the observed stop cause and exit status. |
| `EventuallyReturns` | Every finite path reaches a return under the stated progress and OS assumptions. |

The model resides in `src/validation/lifecycle/model.rs`.
Every transition increases a strict finite rank.
Stateright checks eventual return on this acyclic model.
Weak fairness excludes an infinite pause before an enabled event.
This lane does not provide general temporal-logic or TLA+ support.

Each run retains JSON configurations, checker results, event traces, counterexamples, and compiled source snapshots.
The report binds these artifacts with BLAKE3 hashes.
It records the native executable identity and the Stateright version from the compiled Cargo lock file.
Report schema 3 separates model checks, observed executions, imported traces, deliberate controls, and model replay.

Add an existing schema 1 trace with `--trace`.
The command preserves its original bytes and checks each event through the same Rust transition function.
Imported traces establish protocol conformance, not proof that this tool observed their events.

```sh
devenv shell -- ./target/debug/compiler-lab validate lifecycle \
  --trace runs/lifecycle/cases/normal-exit/trace.json \
  --out runs/lifecycle-import --min-free-mib 64
```

Trace inputs are limited to 64 KiB and 256 events.
Unknown fields and unsupported schemas cause failure.
The Rust checker rejects invalid, incomplete, and trailing events.
Deliberate controls test repeated termination, absent exit-status collection, incorrect result precedence, and incomplete OS-error traces.
Model replay checks saved actions and states against the original configuration and compiled Rust model.
It does not execute the native program.
The report labels this evidence `model_replay`.

This is a finite protocol check, not proof of Rust, OS, signal-delivery, or compiler correctness.
The model abstracts wall-clock time, output bytes, and process identifiers.
Detached descendants and guaranteed signal delivery stay outside its scope.
Verus and Lean proof acceptance stays unchanged.

The Rust compiler, Stateright, host, and recorded observations remain trusted.
Stateright uses hash fingerprints to identify states, so hash collisions remain a checker assumption.
The flake exposes `checks.<system>.lifecycle` for installed CLI execution.
Kernel sandbox controls run through `validate isolation` outside the Nix build sandbox.

### Installed repair sandbox checks

macOS prevents nested sandbox creation during Nix builds.
The two kernel sandbox tests now run as installed CLI controls.
The package retains its other unit tests and `doCheck = true`.
The checker and generator sandbox policies remain unchanged.

```sh
nix run . -- validate isolation \
  --out runs/isolation --min-free-mib 64
```

The command checks frozen-file and trusted-tool write rejection.
Positive controls check case output, generator results, and private temporary files.
Network controls use the same child and local TCP listener before, during, and after network restriction.
A denial needs probe JSON and an OS permission error.
A launch failure cannot count as a denial.
Reports retain exact bytes, permissions, OS errors, command archives, source snapshots, and executable hashes.

### Repair acceptance protocol checks

`repair-protocol` uses the same pinned Rust model checker as `lifecycle`.
It checks a finite acceptance protocol and concrete repair event traces.
It does not run another proof checker or produce new proofs.

```sh
./target/debug/compiler-lab validate repair-protocol \
  --out runs/repair-protocol --min-free-mib 64
```

| Property | Checked rule |
| --- | --- |
| `AcceptedRequiresFrozenClaims` | Acceptance needs the original source, contract, and harness bindings |
| `AcceptedRequiresExecutablePolicy` | Acceptance needs executable preservation or the selected frozen-harness policy |
| `AcceptedRequiresCandidateIdentity` | Candidate, checked source, and checker identities must match throughout verification |
| `AcceptedRequiresBothVerifiers` | Both pinned Verus and Lean must pass |
| `AcceptedRequiresAssumptionAudit` | The native Lean assumption audit must pass |
| `EventuallyDecides` | Every path in the finite acyclic model reaches acceptance or rejection |

Each checked repair row links to an `acceptance_trace` artifact.
The trace records frozen claims, executable policy, source binding, verifier verdicts, audit, final identities, and decision.
The repair command checks this trace before it returns the row.
A later matching identity cannot clear an earlier mismatch.
Unknown results, unsupported results, timeouts, storage limits, and checker errors cannot produce acceptance.

Add recorded traces with `--trace path/to/acceptance-trace.json`.
Trace inputs use schema 1 and allow at most 64 KiB and 128 events.
Unknown fields, duplicate stages, missing acceptance stages, and events after a decision cause failure.
Controls include unsafe early acceptance and deliberate trace changes.
The report retains the model counterexample, command evidence, source snapshots, and artifact hashes.
The flake exposes `checks.<system>.repair-protocol` for installed CLI execution.

This is protocol conformance, not proof that a candidate, verifier implementation, or compiler is correct.
Imported traces remain caller-supplied observations.
Contract checks, recorded hashes, verifier results, and assumption audits remain trusted.
The existing final checker identity audit still checks checker artifacts.
The Rust compiler, Stateright, its hash fingerprints, and the host OS remain trusted.

### Ordered source revisions

`revisions` compiles each revision from a complete source snapshot.
It compares non-incremental builds with clean and retained rustc incremental state.
`--sequence` reads a schema 1 JSON sequence with explicit expected output and exit code.

`--daemon` also selects a private persistent ra-jit or rustd server.
The command records cache state, executable hashes, daemon readiness, and cache protocol traces.
`--internal-toolchain` runs upstream query assertions with an exact dated nightly.

`--alternate-toolchain` repeats the sequence with another compiler and the same retained target.
`--restart-daemons` restarts each selected daemon halfway through its sequence and preserves its private cache.
Both daemon protocols need Rust 1.99.0.
Keep daemon output paths short because Unix socket paths have a fixed length limit.

Revision reports use schema 2. Sequence inputs and cache traces use schema 1.

```sh
./target/debug/compiler-lab validate revisions \
  --internal-toolchain nightly-2026-10-19 \
  --out runs/validation-revisions
```

### Cache publication protocol

`cache-protocol` checks a finite native Rust model through the existing Stateright dependency.
The compiler and daemons retain all cache operations.
The model checks publication and reuse eligibility.

```sh
./target/debug/compiler-lab validate revisions \
  --toolchain 1.99.0 --alternate-toolchain 1.99.1 \
  --daemon rustd --daemon ra-jit --restart-daemons \
  --out runs/cp --min-free-mib 64

./target/debug/compiler-lab validate cache-protocol \
  --trace runs/cp/cache-protocol/targets/reused-incremental/probe/trace.json \
  --out runs/cache-protocol --min-free-mib 64
```

Each compiler-cache decision model has two request slots.
The command checks executable and library protocols separately.
It also detects and replays a deliberate stale-reuse failure.

| Property | Checked rule |
| --- | --- |
| `SuccessfulResultMatchesInputs` | A successful result has the requested input key |
| `SuccessRequiresBuildOrValidReuse` | Success needs a verified build or a valid cached result |
| `SuccessRequiresArtifactIdentity` | The captured output matches its artifact identity |
| `SuccessRequiresCurrentEpoch` | A result belongs to the current daemon request and epoch |
| `SuccessRequiresRuntimeComparison` | Executable output and exit status match the expected result |
| `FailedBuildCannotPublish` | A failed or unverified build cannot publish an output |
| `EventuallyReports` | Every finite acyclic path reaches its final report |

Keys bind declared Rust sources, transitive dependency sources, manifests, compiler records, and command configuration.
Direct rustc keys also include dependency artifacts.
Configuration identity includes ambient environment values.
Reports retain digests, not secret values.
These records do not describe every rustc file access.

The command deletes each previous output before a fresh build.
A failed build cannot promote an old output snapshot.
Invalid successful publications make the revision campaign fail.
Actual traces record compiler invocations. They do not infer internal cache hits.
Cache file counts show cache state, not proof of internal reuse.

Daemon epochs use socket device, inode, and change timestamps.
`daemon-epochs/` retains the metadata.
A restart during a request prevents a successful result.
A new request can use valid persistent artifacts under a new epoch.

Trace inputs allow at most 4 MiB, 4,096 events, and 255 requests.
Unknown fields, stale identities, incomplete requests, and events after the final result cause failure.
The report retains command evidence, immutable output snapshots, compiled model sources, and a replayable counterexample.
The flake exposes `checks.<system>.cache-protocol` for the installed command.

#### Concurrent instrumented build cache

The command also checks a separate model for the real `BuildCache` in `src/coverage_cache.rs`.
`--actors` and `--keys` each default to two and accept two or three.
The model covers per-key and global locks, temporary installations, sealing, atomic publication, protected copies, eviction, interruption, and recovery.

```sh
./target/debug/compiler-lab validate cache-protocol \
  --actors 3 --keys 2 --check-lifecycle \
  --timeout-ms 120000 --out runs/cache-actors --min-free-mib 128
```

The model checks these safety rules:

- Readers cannot use partial entries.
- Copied binary and mapping identities agree.
- Eviction cannot interrupt a protected copy.
- Interruption cannot publish an unsealed entry.

Each actor executes one bounded operation and allows at most one publication interruption.
The progress property assumes fair enabled transitions and eventual OS lock release.
It does not establish progress for arbitrary repeated crashes, lock schedules, or OS failures.

Report schema 2 records selected bounds, model results, counterexample replay, native schedules, source snapshots, and artifact hashes.
The deliberately invalid model allows publication before sealing.
Its retained counterexample must fail the named safety property again during model replay.
This control does not establish a defect in the real cache.

Native cases execute real cache operations with synthetic executable and mapping inputs.
Explicit socket barriers control event order without timing-dependent sleeps.
Observed lock acquisition uses synchronized nonblocking attempts.
Each blocked event follows a real kernel lock refusal at that schedule point.
Normal cache calls retain blocking lock acquisition without probe allocation.
Each case retains a checked model schedule, native events, process results, and file snapshots.

A failed run-copy operation removes only files that it creates.
It preserves existing run artifacts and the sealed cache entry.

| Native case | Required observation |
| --- | --- |
| `publication-visibility` | A reader blocks until the publisher seals and publishes the entry. |
| `protected-copy-eviction` | Eviction blocks until both protected copies complete. The run copy remains unchanged. |
| `interrupted-publication-recovery` | SIGKILL leaves an unsealed temporary installation. Recovery removes it before a later publication succeeds. |

These cases use two active logical actors, even when the model bound is larger.
Setup and recovery can start more processes.
Native evidence covers selected safe schedule prefixes, not all native schedules or native liveness.
The report separates `model_replay` from `native_reproduction`.
Publication and recovery cases link the invalid-model control and record that the real cache prevents its bad observation.
Worker errors, timeouts, storage stops, and incomplete schedules cannot pass.

The model assumes advisory locks, atomic same-filesystem rename, enough storage, and no external cache writer.
It does not prove power-loss durability, compiler output correctness, or OS correctness.


This checks a finite protocol, not compiler correctness or upstream cache internals.
Imported traces and compiler markers remain trusted observations.
The Rust compiler, Stateright fingerprints, host OS, and file capture remain trusted.
Verus and Lean acceptance remain unchanged.


### MIR validation

`mir` uses three checks for each built-in fixture. It emits MIR, it runs `-Zvalidate-mir`, and it runs `-Zvalidate-mir` with `-Zmir-opt-level=4`. `--dump-mir` keeps pass output for one rustc filter.

`--backend` selects the compiler for executable comparisons. MIR emission and validation always use the rustc frontend.

`--compare-executables` executes the optimized and unoptimized child binaries. `--debug-toolchain` repeats the checks with a linked debug-assertion compiler. That option also needs `--debug-provenance` with a build record.

### Backend matrix

`matrix` runs selected checks for one or more Rust backends. The checks keep their own reports. A shared summary records each outcome.

```sh
./target/debug/compiler-lab validate matrix \
  --backend rustc \
  --backend cg-clif \
  --toolchain nightly-2026-10-19 \
  --out runs/validation-matrix
```

| Option | Default | Function |
| --- | --- | --- |
| `--backend` | `rustc` | Select rustc, cg-clif, or cg-gcc. |
| `--check` | Every check | Select `revisions`, `mir`, `conformance`, or `corpus`. |
| `--fixture` | Three fixtures | Select conformance fixtures. |

Each backend uses its own subdirectory, such as `rustc/` or `cg-clif/`. Duplicate backend and check selections are rejected. cg-gcc needs `--gcc-backend`, `--gcc-sysroot`, and `--gcc-library`.

`revisions` also accepts `--backend`. Persistent daemons need the rustc backend, because each daemon selects its own code generation.

### Semantic conformance

`conformance` executes fixed fixtures for aggregates, enums, generics, trait objects, closures, function pointers, moves, constants, cross-crate generics, and unwinding. It compares stdout and exit status at optimization levels 0 and 2.

```sh
./target/debug/compiler-lab validate conformance \
  --fixture aggregates \
  --fixture cross-crate-generics \
  --out runs/validation-conformance
```

`--mode daemon` uses a persistent compiler server instead of a separate rustc process. `--mode compiletest` runs the upstream bootstrap harness from a clean Rust checkout:

```sh
./target/debug/compiler-lab validate conformance \
  --mode compiletest \
  --rust-checkout .tools/rust-validation \
  --rust-revision 6a58677913ae3e443146503de3933abef0b2eda3 \
  --suite-filter tests/ui/consts/tuple-struct-constructors.rs \
  --toolchain nightly-2026-10-19 \
  --max-storage-mib 16384 \
  --timeout-ms 1800000 \
  --out runs/validation-compiletest
```

The checkout must contain the commit identity and the required submodules. `--llvm-config` and `--llvm-filecheck` select external LLVM tools. The harness can download its pinned CI LLVM archive. Upstream directives own the test expectations.

On macOS, bootstrap sets `DYLD_LIBRARY_PATH` to the stage0 compiler libraries. The selected C compiler must therefore match the stage0 LLVM. The `validation` development shell puts the host compiler first for this reason.

### Saved failure regression

`regression` accepts a lab, reduction, or source-fuzz bundle. It reproduces the saved failure with the recorded compiler arguments and references. `--control` marks an intentional fault or diagnostic-panic control.

```sh
./target/debug/compiler-lab validate regression \
  --bundle runs/source-campaign/failures/trial-000000 \
  --out runs/validation-regression
```

`--source` accepts standalone Rust source with `--failure-kind` and an exact `--diagnostic` marker. The command writes `failure.json` only after it reproduces the selected predicate.

`--latest-nightly` rechecks the installed nightly without an update. `--bisect` limits a compiler search with `--bisect-start` and `--bisect-end`. The command records external tool output, not a confirmed compiler defect.

### Pinned project corpus

`corpus` compares `cargo check`, `cargo build`, and `cargo test` outcomes for a pinned project. The built-in workspace has two crates and a controlled dependency edit. `--manifest` selects a schema 1 project manifest with BLAKE3 tree identities.

The lab adds owner write permission to its copied source files.
It preserves executable bits and leaves the original inputs unchanged.
This supports dependency edits from read-only snapshots.

`--allow-git` permits HTTPS Git acquisition at exact commit identities. Without that option, the command accepts snapshots only. The command reports each stage separately:

| Stage | Meaning |
| --- | --- |
| `check` | The project type-checks. |
| `build` | The project builds its binaries and tests. |
| `test` | The project test binary passes. |

A reference failure can make a candidate outcome unverified. The command does not count an unavailable tool as a pass.

### Optional Rust build systems

`build-system` compares build products, not compiler backends.
Each adapter uses the same source snapshot, compiler, target, profile, features, and lockfile.
The existing `rustPlatform.buildRustPackage` package remains the Nixpkgs baseline.
The default development shell and compiler lanes do not change.

| Adapter | Native integration | Recorded reuse boundary |
| --- | --- | --- |
| `mantle` | Pinned Nickel inputs and the Mantle interchange contract | Separate evaluation, planning, realization, and retained-state results |
| `crane` | `buildDepsOnly`, `buildPackage`, and `cargoArtifacts` | Dependency artifacts after application edits and dependency changes |
| `crate2nix` | Preserved `Cargo.nix` and `buildRustCrate` | Per-crate derivations and regenerated dependency graphs |
| `naersk` | `buildPackage` with explicit Cargo and rustc overrides | Dependency and application stages |
| `nixpkgs` | Existing `buildRustPackage` with `cargoLock` and `cargoHash` | Vendored dependencies and complete package builds |
| `buck2` | Pinned Buck2, prelude, toolchain, and private daemon state | Native library, binary, and test targets |
| `bazel` | Pinned Bazel, `rules_rust`, toolchain, and private output state | Native build and test targets with Build Event Protocol records |

Select one adapter or a comma-separated adapter list.
Use a new output directory for each command.
Setup gets tools.
Prefetch gets dependencies but does not establish a validation pass.

```sh
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter crane --adapter crate2nix --adapter naersk --adapter nixpkgs
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab validate build-system \
  --adapter crane,crate2nix,naersk,nixpkgs --phase prefetch \
  --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-prefetch
nix develop --command ./target/debug/compiler-lab validate build-system \
  --adapter crane,crate2nix,naersk,nixpkgs --phase validate --check-lifecycle \
  --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-validation
```

`--setup` selects a different setup receipt.
`--source` selects the compiler-lab snapshot.
`--profile dev` selects the development profile instead of `release`.
`--min-free-gib` adds a caller-selected setup storage guard.
The validation limits apply independently through the existing `Session`.

Buck2 keeps release provenance separate from runtime executable identity.
It checks source-revision, executable BLAKE3, and native object build-ID forms against their corresponding identities.
The release archive SHA-256 pin remains mandatory.
An executable digest alone does not prove the upstream source-to-binary relation.

The optional identity regression needs the full checkout and the declared build-system shell.
It does not add Python inputs to default package tests.

```sh
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::buck2_identity_checks_native_hashes_build_ids_and_release_binding \
  -- --ignored --exact
```

Buck2 setup gets Clang, LLD, LLVM utilities, and binary utilities from the pinned Nixpkgs revision.
It preserves the `clang++` invocation name because the driver name can select C++ behavior.
Native commands use the fixed PATH in the setup receipt.
Bazel uses the declared Bash and utility runtime for its actions and tests.
Neither adapter uses the host PATH as a fallback.
Workspace test runtimes for Buck2, Bazel, and Mantle include Git from the pinned Nixpkgs revision.

Run the optional runtime regressions after native setup.
These checks verify tool execution, not complete adapter acceptance.

```sh
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter buck2 --adapter bazel --root .tools/build-system-native
export COMPILER_LAB_NATIVE_SETUP="$PWD/.tools/build-system-native/setup.json"
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::declared_cpp_driver_links_and_executes_standard_library_program \
  -- --ignored --exact
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::declared_test_runtime_executes_bash_and_test_runner_utilities \
  -- --ignored --exact
```

Validation forbids downloads and remote substitution.
It checks cold builds, warm reuse, source edits, dependency edits, lockfile changes, features, and build-script output.
Retained-state products must match fresh-state products and direct Cargo results.
Compiler-lab products must execute the existing self-probe.
Controlled compilation failure, stale generated inputs, invalid dependencies, and timeout remain separate from unexpected failures.

Mantle realization needs x86-64 Linux, bubblewrap, and enabled user namespaces.
Mantle creates its run-local output and native state directories before planning.
It preserves retained outputs for warm reuse.

Run Mantle validation as namespace root with `unshare --user --map-root-user`.
This gives storage accounting access to kernel-created mode-000 overlay work directories without changes to host credentials or file permissions.
The existing inner process and network isolation remain active.
Retained tool archives and workspace builds need a larger finite storage budget than the small corpus alone.

```sh
nix develop .#build-system --command unshare --user --map-root-user -- \
  ./target/debug/compiler-lab validate build-system \
  --adapter mantle --phase validate --check-lifecycle \
  --timeout-ms 1800000 --max-storage-mib 131072 --min-free-mib 1024 \
  --out runs/build-system-mantle-validation
```

Its setup needs exact revisions for Mantle, onix-artifact, tigerstyle-rs, Octet, Cairn, Valence, and Basalt.
Supply them with `--mantle-source`, `--artifact-source`, `--tigerstyle-source`, `--octet-source`, `--cairn-source`, `--valence-source`, and `--basalt-source`.
Setup checks their source identities.
Setup-local Git configuration changes transport paths.
It preserves canonical Cargo lockfiles and exact source identities.

Mantle archives preserve every vendor file, including nested directories named `target`.
The archive writer excludes only source-root `.git` and `target` directories.

The pinned Mantle producer emits plan and build fields that its upstream report contracts do not describe.
The lab uses the declared `compiler-lab-mantle-report-contracts-v1` profile for these reports.
Setup applies [`nix/mantle-report-contracts.patch`](nix/mantle-report-contracts.patch) to a separate Nix source derivation.
Mantle executables and build recipes still use the original pinned source.

Both JSON Schema and Nickel admission use the corrected contract source.
Setup executes positive fixtures, original fixture rejections, and focused negative controls through pinned Nickel.
Controls cover complete nested records, numeric domains, UTF-8 bounds, semantic predicates, invariants, and unknown fields.
The profile records original and corrected sources, contracts, generators, and patch hashes separately.

Before Python report admission starts, Rust checks profile hashes, raw tool paths, and executable digests.
Runtime checks also verify source and runtime-directory NAR hashes.
An old or altered setup receipt cannot authorize reports.
Upstream rejection evidence remains separate from corrected-profile acceptance.

Do not place credentials in source bundles or build environments.
Unsupported requested stages and absent tools produce non-success results.
Private Cargo sources need complete Git object histories, not only valid pinned source trees.

Reports retain source identities, lockfiles, generated build files, effective settings, tool versions, commands, product hashes, and native observations.
The lab checks executable output, exit status, and test outcomes separately from native build reports.
Malformed or unsupported report formats cannot establish success.
Owned cancellation must stop the requested work without termination of unrelated builders.
The command does not clear shared stores or change user configuration.

The opt-in [build matrix](.github/workflows/build-system.yml) retains successful and failed evidence.
Private release assets can carry reports when Actions artifact storage is unavailable.
Private source transport needs a private repository and the exact source release tag.
The workflow restricts token exposure to source-download and evidence-upload steps.
Source archives and reports remain subject to their upstream licenses.

Linux jobs use Ubuntu 22.04.
The workflow checks user mapping and separate network namespaces before isolation-dependent adapters.
Approved cleanup removes only Android and .NET SDK directories from temporary Linux runners.

The opt-in matrix runs all seven adapters on Linux.
Set `include_darwin` for manual runs, or `COMPILER_LAB_BUILD_SYSTEM_DARWIN=true` for verification-branch pushes.
Darwin excludes Mantle realization.
Mantle requests on unsupported hosts return `unavailable` with a non-success exit status.
Normal hosted stages have 30-minute deadlines.
Controlled timeout cases retain their short deadlines.

| Source | License record |
| --- | --- |
| Mantle | `AGPL-3.0-or-later`, in [the pinned Mantle manifest](src/validation/build_system/mantle-pins.json) |
| Crane and crate2nix | `MIT OR Apache-2.0`, in [the pinned Nix manifests](src/validation/build_system/nix-pins.json) |
| naersk, Nixpkgs, and rust-overlay | `MIT`, in the pinned Nix manifests |
| Buck2 | [Apache-2.0](https://github.com/facebook/buck2/blob/9a1876786f32806f6b65fc51f4c1c3077efc38a5/LICENSE-APACHE) |
| Reindeer | [MIT](https://github.com/facebookincubator/reindeer/blob/f5f72fb48cdad0a3814d26fca0930144e658cf0b/LICENSE) |
| Bazel | [Apache-2.0 and additional notices](https://github.com/bazelbuild/bazel/blob/9.3.1/LICENSE) |
| `rules_rust` | [Apache-2.0](https://github.com/bazelbuild/rules_rust/blob/0.75.0/LICENSE.txt) |

Tool bootstrap compilers remain separate from the compiler under test.
The selected compiler, upstream build tools, Nix store, sandbox configuration, host, and product checker remain trusted.
A matching product or cache receipt does not prove compiler correctness, global reproducibility, complete sandbox protection, or release readiness.

#### Native Linux verification

The final Linux campaigns used `aspen1`, source `9c90af3`, and Rust `1.99.0`.

| Adapter | Passing validation stages | Checked products |
| --- | ---: | ---: |
| Mantle | 23 | 15 |
| Crane | 23 | 15 |
| crate2nix | 23 | 15 |
| naersk | 23 | 15 |
| Nixpkgs | 23 | 30 |
| Buck2 | 23 | 15 |
| Bazel | 23 | 15 |

Every adapter passed all eight intended-cause controls, native tests, and both fresh and retained workspace self-probes.
Nixpkgs exercised both dependency-input variants.
All 2,188 finite lifecycle checks passed.
Integrity checks matched all 14 raw remote reports to their retained SHA-256 identities.

Evidence indexes reside in `runs/issues-aspen-native/9c90af3/`.
Raw reports remain under `/var/tmp/compiler-lab-native.PSluFg/runs-9c90af3/` on `aspen1`.

The remaining Darwin runs are unverified under the approved verification scope.
No GitHub Actions run supplied these final results.

### Debugger inspection

`debugger` compiles a fixed program with debug information. It launches LLDB through the Python SB API. The check requires two resolved breakpoints, the expected source locations, three stack frames, and exact local values.

```sh
./target/debug/compiler-lab validate debugger \
  --debugger /usr/bin/lldb \
  --out runs/validation-debugger
```

The debugger must support the Python SB API. The batch session must also have permission to debug processes. A denied permission produces `unavailable` with the LLDB output. The command records breakpoint identifiers, hit counts, frames, local types, and values.

### Source mutation campaigns

`source-fuzz` compiles syntax-aware mutations from an explicit Rust corpus. The programs do not execute. A campaign accepts `--trials`, `--seed`, `--max-source-bytes`, and an optional `--manifest`.

```sh
./target/debug/compiler-lab validate source-fuzz campaign \
  --trials 100 \
  --seed 1 \
  --out runs/validation-source-fuzz
```

An internal-feature seed needs `--include-internal`. Each failure has an explicit contract, such as an ICE marker or an assertion. `--reduce-steps` limits same-ICE reduction attempts.

`source-fuzz replay` compiles one exact trial artifact with its original contract. The replay rejects a changed source, a changed failure kind, or a changed marker.

### Memory and unsafe code

`memory` checks validity before a native compiler comparison. The default detector is Miri at the date-pinned `nightly-2026-10-19`. `--detector address` selects AddressSanitizer.

```sh
nix develop .#validation --command \
  env MIRI_SYSROOT="$PWD/.tools/miri-sysroot" \
  cargo +nightly-2026-10-19 miri setup

nix develop .#validation --command ./target/debug/compiler-lab validate memory \
  --detector miri --detector-toolchain nightly-2026-10-19 \
  --miri-sysroot "$PWD/.tools/miri-sysroot" --check-lifecycle \
  --timeout-ms 180000 --max-storage-mib 2048 --min-free-mib 256 \
  --out runs/validation-memory
```

`--miri-sysroot` uses a prepared sysroot without changes. `--case-manifest` imports sources with explicit validity contracts. The report separates detector rejection, control failure, reference invalidity, and candidate defect. An invalid control case must fail.

The scheduled Linux and Darwin protocol jobs run this lane.
They need four valid fixtures and rejection of the invalid-heap control.
Setup logs and run evidence remain in CI artifacts for fourteen days.
Miri checks selected executions under its memory model. It does not prove validity for all inputs.

### Bounded symbolic integer and evaluator proofs

`kani` is a separate optional proof lane.
It uses Kani 0.68.0, CBMC 6.11.0, and `nightly-2026-08-21` at the pinned Rust commit.
This toolchain does not replace the project toolchain or the Miri toolchain.

`src/integer.rs` supplies the concrete word operations.
`Case::expected` and the proof harnesses execute the shared functions in `src/evaluator.rs`.
Import `Condition` and `Step` from `compiler_lab::evaluator`.
Saved case JSON retains schema 1.

| Proof group | Harnesses | Domain |
| --- | --- | --- |
| Wrapping arithmetic, shifts, and rotation | 7 | Unrestricted `u64` operands. |
| XOR, AND, and OR truth tables | 3 | Unrestricted words and any bit position from zero through 63. |
| Scalar instruction | 1 | All operations and unrestricted operands and immediates. |
| Branch selection | 1 | All conditions and operation pairs, with unrestricted operands, pivots, and immediates. |
| Loop execution | 1 | All operations and loop limits from zero through four, including zero iterations. |
| Program composition and final result | 1 | Zero through four instructions of any kind, with loop limits from zero through four. |

The production evaluator retains its larger bounds of 256 instructions and 32 loop iterations.
These proofs do not cover every production-sized program.
`src/validation/kani/harnesses.json` records each claim and input domain.
Manifest and report schema 2 record the structural bounds and a separate unwind bound for each harness.
The edition is 2021.

The loop and program checks use compositional proofs to avoid repeated concrete arithmetic expansion.
The loop proof uses a deterministic operation model.
The program proof uses a deterministic instruction-transition model.
Each model assigns an unrestricted `u64` result to each new argument tuple.
Equal argument tuples retain the same result.
Each cache has eight entries, and assertions check its capacity.

The loop proof depends on all ten concrete operation proofs.
The program proof depends on the scalar, branch, and loop proofs.
Reports disclose these models in `abstraction` and their obligations in `dependencies`.
Lane acceptance needs every dependency to pass.
Model-based counterexamples need not reproduce concrete arithmetic.
The deliberate counterexample controls use concrete execution, not these models.

Loop and program proofs, and the omitted-iteration control, use an unwind bound of six.
Other harnesses use two, including the deliberate insufficient-unwind control.

```sh
nix develop .#validation --command python3 nix/setup-kani.py
cargo build --locked
./target/debug/compiler-lab validate kani \
  --kani .tools/kani/kani-0.68.0/bin/kani-driver \
  --check-lifecycle --timeout-ms 120000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/validation-kani
```

The setup command explicitly downloads the pinned release into `.tools/kani`.
It uses separate Cargo and Rustup state and records identities in `.tools/kani/identity.json`.
The lane compares installed release files with the pinned SHA-256 archive before it runs proofs.
`--kani-bundle` selects an explicit archive when the default download path is not available.

The rotation, signed-branch, and omitted-iteration controls must produce counterexamples and concrete playback code.
The insufficient-unwind control must remain `unverified` because its loop exceeds the bound.
`lane_success` needs fourteen proofs and all four expected controls.
An expected counterexample or incomplete-unwind control does not become a proof.

The output directory retains sources, bounds, tool identities, raw property results, counterexample playback, command evidence, and hashes.
`proved` needs the named assertion and complete safety and unwind checks.
Timeouts, storage limits, unsupported constructs, solver errors, and incomplete evidence cannot count as proofs.

Kani, its Rust compiler, CBMC, and the solver remain trusted.
The functional models and their interpretation remain part of the trusted proof setup.
These bounded results do not prove compiler correctness or replace Miri and Stateright.

### Finalized AArch64 artifact proofs

`assembly-proof` checks native AArch64 CLIF artifacts through a pinned HOL Light kernel and the s2n-bignum ISA model.
It does not change the comparison lanes or the pinned RISC-V control.
Each result applies to one captured function and one mathematical case specification.
A successful native execution or tool setup cannot establish this result.

The capture occurs after JIT finalization.
It includes the complete function buffer, padding, constant pools, captured address, compiler flags, ISA features, and calling convention.
External relocations receive rejection.
Normal native execution does not copy executable bytes.

Capture needs a native AArch64 host.
A Linux checker can recheck retained AArch64 certificates without compiler execution.

The mathematical specification states wrapping arithmetic, masked shifts, signed comparison, branches, bounded loops, and the final rotation/XOR.
It does not depend on a second compiled reference executable.
The machine theorem quantifies over all pairs of `u64` inputs and every initial model state under the retained call preconditions.
The Kani four-instruction and four-iteration bounds do not apply.

| Claim element | Required condition |
| --- | --- |
| Code | Exact finalized bytes at the captured address |
| Inputs | Arguments in X0 and X1 |
| Stack | A 16-byte-aligned SP and a one-MiB modular stack range separate from code |
| Return | Aligned X30 return address separate from code and stack |
| Result | X0 equals the independent case specification for every valid input |
| Execution | The model's total eventual-execution relation closes every reachable path |
| ABI | Preserved registers and SP remain unchanged |
| Memory | Reads stay within code or stack. Writes stay within stack. The event condition covers transient accesses. |

Setup authenticates the upstream source archives and complete checker closure.
Use a new setup directory.
The command needs Nix with flakes and Python 3.
Initial acquisition needs network access.

The pinned build declares Bash and patches build-time script interpreters.
Linux setup does not need a `/bin/bash` sandbox bind.

```sh
nix develop .#build-system --command python3 nix/setup-assembly-proof.py \
  --out .tools/assembly-proof-checker
nix develop --command cargo build --locked
./target/debug/compiler-lab validate assembly-proof \
  --proofs-root .tools/assembly-proof-checker \
  --case src/validation/assembly_proof/scalar.json \
  --check-lifecycle --timeout-ms 600000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/assembly-proof-scalar
```

The default requests `none`, `speed`, and `speed_and_size` as separate results.
`--optimization speed` selects one mode.
The `branch.json` and `loop.json` fixtures select the corresponding control-flow examples.
`--seed` and `--size` select normal generated cases when `--case` is absent.
`--max-steps` limits proof search, not the theorem's input domain.
An incomplete machine execution bound remains unverified.

The other scalar fixtures reside in `src/validation/assembly_proof/operations/`.
The signed and unsigned comparison fixtures reside in `src/validation/assembly_proof/conditions/`.
The pinned loop artifact in `none` mode uses UDIV, which the pinned decoder does not support.
The [artifact workflow](.github/workflows/assembly-proof.yml) expects a separate `unverified` result for that case.
That result does not count as an artifact proof.

Native checks cover ten scalar fixtures, three branch fixtures, and one limit-one loop fixture:

| Mode | Proved artifacts | Unverified artifacts |
| --- | ---: | ---: |
| `none` | 13 | 1 |
| `speed` | 14 | 0 |
| `speed_and_size` | 14 | 0 |
| Total | 41 | 1 |

The evidence contains 82 successful primary kernel runs and 492 rejected controls.
These results use source `a2b04674` and its recorded CLI digest.
Current-CLI smoke results remain separate from that matrix.

Each accepted artifact needs two fresh kernel executions and all rejection controls.
Controls cover stale bytes, stale specifications, changed claims, unexpected axioms, wrong results, unsupported instructions, incomplete bounds, and changed or absent evidence files.
A retained canonical certificate can receive a fresh independent kernel check without another compiler execution:

```sh
./target/debug/compiler-lab validate assembly-proof \
  --proofs-root .tools/assembly-proof-checker \
  --recheck runs/assembly-proof-scalar/artifact-0 \
  --check-lifecycle --timeout-ms 600000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/assembly-proof-recheck
```

The evidence directory retains the case, exact bytes, mathematical specification, canonical proof script, assumptions, bounds, identities, raw output, and control results.
The offline validator compares retained files with their canonical forms before kernel execution.
A copied success marker, caller-supplied launcher, or binary hash cannot authorize admission.
Missing tools, truncated output, resource limits, unsupported behavior, and incomplete evidence produce explicit non-proof outcomes.

The canonical certificate includes the current proof procedure.
A procedure change needs new certificate copies and proof identities.
Preserve the original evidence and reports.
Only fresh current-checker acceptance counts as a new proof.

The [infrastructure assessment](src/validation/assembly_proof/assessment.json) records the Islaris, Sail, and HOL alternatives and their limits.
HOL Light uses revision `d30e8239887b2348a063f82232a864de1cc2df15`.
The s2n model uses revision `330672965f9ee29eaa27df14c484806d7b8ef0bc`.
The pinned model lacks UDIV and SDIV semantics.
Artifacts with reachable unsupported instructions cannot receive proof acceptance.
The source archives retain upstream licenses and notices.

The [main HOL Light license](https://github.com/jrh13/hol-light/blob/d30e8239887b2348a063f82232a864de1cc2df15/LICENSE) uses two-clause BSD terms.
Some HOL files use separate terms.
The [s2n license](https://github.com/awslabs/s2n-bignum/blob/330672965f9ee29eaa27df14c484806d7b8ef0bc/LICENSE) offers `Apache-2.0 OR ISC OR MIT-0`.

The mathematical specification, HOL kernel and libraries, OCaml runtime, s2n decoder, ISA model, proof generator, Nix closure, and host remain trusted.
The kernel axiom check rejects axioms outside its initial set.
No SMT summary can establish acceptance.
The model describes sequential little-endian AArch64 execution, not system exceptions, memory translation, speculation, hardware, or an operating system.
The result does not establish universal compiler correctness.

### Pinned Terrane validation

`terrane` is an optional external validation lane.
It does not change default compiler lanes or import proof authority from Terrane.

The [pins](src/validation/terrane/pins.json) select public Terrane revision `4848e701cc72788bcf8370e5ee6b0d02517f1500` and the exact source archive SHA-256.
The verifier is Verus `0.2026.10.18.7d82994`.
Runtime builds use `nightly-2026-10-14`, its exact Rust commit, and pinned native tools.

```sh
nix develop .#validation --command python3 nix/setup-terrane.py
cargo build --locked
./target/debug/compiler-lab validate terrane \
  --check-lifecycle --timeout-ms 300000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/validation-terrane
```

Setup explicitly downloads the immutable source archive, Nix tools, and locked Cargo dependencies.
It retains Nix tool roots under `.tools/terrane`.
Validation uses offline Cargo builds and a new target directory for each run.
Supported verifier hosts are Apple Silicon macOS, Intel macOS, and x86-64 Linux.

| Surface | Accepted scope |
| --- | --- |
| Arithmetic | Fresh Verus checks for `fold_expr` and an explicit six-operation semantic bridge. |
| Provenance | Local predicates over caller-supplied metadata. No proof-truth or downstream-authority claim. |
| Runtime | Concrete comparisons between Terrane `fold_expr` and `compiler_lab::integer::apply`. No proof claim. |

The bridge covers wrapping ADD, SUB, and MUL, plus bitwise AND, OR, and XOR over unrestricted `u64` operands.
Shifts, comparisons, division, and rotation stay outside this bridge.
Runtime inputs include boundary pairs and seeded operands.
The default uses four cases. `--cases` accepts one through 64.

The arithmetic crate contains seven upstream modules and an appended bridge.
It retains the upstream legacy mutable-reference postcondition mode.
The value-based arithmetic bridge does not extend evaluator proof bounds or establish compiler correctness.

The report separates frontend acceptance, fresh proof outcomes, and runtime agreement.
Proof admission needs unchanged source, complete verifier output, exact named-function evidence, and the named false-claim rejection.
Arithmetic admission also needs successful runtime comparisons.
Partial, stale, malformed, timed-out, and resource-limited results cannot establish proof success.

Add `--include-wasm` to check the standalone Wasm source in native postcondition mode.
The pinned source currently fails that frontend check with mutable-reference postcondition errors.
The report preserves this failure, leaves its proof unverified, and admits no Wasm claim.

Evidence includes the complete source archive, source inventory, generated inputs, Cargo lock and configuration, tool hashes, commands, diagnostics, and native results.
Bundles preserve Terrane's MPL-2.0 license and source notices.
No Terrane source becomes a default crate dependency.

The Nix store, compilers, Cargo dependencies, Verus, bundled vstd, Z3, and host remain trusted.
Provenance metadata cannot replace fresh verification.
These checks do not establish complete Wasm semantics, verifier soundness, release eligibility, or downstream authority.

### Isolated statement audits

`statement-audit` checks formal statement pairs against frozen references.
It uses isolated SemantEq revision `f92767000e14d11744580946980cf874324f5d19`, Lean `4.30.0-rc1`, and pinned Mathlib.
It does not change the global Lean toolchain or the existing repair acceptance policy.
The Lean 4.33 corpus profile reports `unsupported`.

```sh
nix develop .#statement-audit --command cargo build --locked
nix develop .#statement-audit --command python3 nix/setup-semanteq.py \
  --root .tools/semanteq --min-free-mib 256
nix develop .#statement-audit --command python3 nix/statement-audit-smoke.py \
  --lab ./target/debug/compiler-lab --semanteq-root .tools/semanteq \
  --out runs/statement-audit-pilot
```

For selected positive fixtures, use the command directly:

```sh
./target/debug/compiler-lab validate statement-audit \
  --semanteq-root .tools/semanteq \
  --case alpha-renaming --case logical-rearrangement \
  --case definitional-unfolding \
  --timeout-ms 120000 --max-storage-mib 512 --min-free-mib 128 \
  --check-lifecycle --out runs/statement-audit-positive
```

The versioned [fixture manifest](tests/fixtures/statement-audit/manifest.json) fixes the reference, candidate, and goal roles.
The [corpus map](tests/fixtures/statement-audit/corpus.json) binds the source, contract, harness, module, and every generated obligation.
Missing, duplicate, or extra obligations receive rejection.
[Reference reviews](tests/fixtures/statement-audit/reviews.json) record the automated reviewer, source hashes, scope, and limits.
They do not constitute human approval or a proof of source intent.
Translator-generated references remain regression baselines.

Acceptance needs both successful equivalence directions under the fixed strict profile.
The driver supports restricted search and externally supplied pure proof expressions through `--proofs`.
Logical rearrangement uses explicit proof terms because the fixed search does not satisfy its reference-use check.
Unapproved declarations, assumptions, imports, instances, helpers, and executable commands receive refusal.
The allowed transitive axioms are `propext`, `Classical.choice`, and `Quot.sound`.
Only the controlled assumed statement can use the placeholder axiom.

Reports keep `proof_status` separate from `statement_audit`.
Refusal, inconclusive, unsupported, unavailable, timeout, storage limit, and harness error remain non-success results.
A zero process exit cannot replace successful structured audits.
A control campaign can report `controls_passed: true` while its selected negative cases make `passed` false.
The pilot driver checks these expected negative outcomes without converting them into equivalence proofs.

The real pilot receipt is `runs/issues-statement-pilot-verified-complete/pilot.json`.

| Pilot check | Observed result |
| --- | --- |
| Positive fixtures | Four passed. |
| External proof audits | Both directions passed. |
| Negative fixtures | Twelve inconclusive outcomes and eight refusals. |
| Protocol controls | Source replacement, stale identity, zero-exit failed audits, and deadline cancellation met expectations. |
| Lean 4.33 corpus | Unsupported. No cross-version proof identity receives acceptance. |

Evidence retains exact sources, elaborated identities, obligation maps, proof expressions, module closures, tool hashes, axioms, configuration, and raw verdicts.
Relevant input or loaded-artifact changes invalidate the result.
`Session` bounds compilation and search together and preserves process-group termination and cleanup evidence.
The [pilot guide](tests/fixtures/statement-audit/guide.json) supplies proof-input schemas, review steps, continuation commands, licenses, and measured receipts.

The Lean kernel, pinned auditor, Mathlib, isolated build, and trusted formal references remain part of the trust boundary.
Equivalence evidence does not establish natural-language intent, source execution, machine-code correctness, termination, ABI preservation, or memory safety.
SemantEq, Lean, and Mathlib retain their upstream Apache-2.0 notices.


### Target and runner evidence

`target` compiles and executes one target through a named mode:

| Mode | Execution evidence |
| --- | --- |
| `compile-only` | The target artifact and compiler output. |
| `native` | Direct host execution of the target binary. |
| `wasmtime` | Explicit Wasmtime Cranelift and Winch execution. |
| `emulator` | Execution through an external emulator and runner arguments. |
| `ssh` | Execution on a dedicated remote endpoint. |

```sh
./target/debug/compiler-lab validate target \
  --target wasm32-unknown-unknown \
  --mode wasmtime \
  --out runs/validation-wasm
```

`--mode emulator` needs `--runner`. Each `--runner-arg` value is one argument, and exactly one value must contain `{binary}`. `--mode ssh` needs `--endpoint` and `--isolated-endpoint`. The command rejects shared endpoints.

Cross-target execution records the compiler sysroot, linker, runner, target, architecture, operating system, and artifact hashes. Compilation alone does not prove that the target executes.

### Versioned snapshots

`snapshots capture` keeps normalized function bodies from one producer. The `mir` producer uses `-Zunpretty=mir`. The `charon` producer reads the LLBC JSON from a pinned Charon binary.

```sh
./target/debug/compiler-lab validate snapshots \
  --toolchain nightly-2026-10-19 \
  --out runs/snapshot-mir \
  capture --source src/validation/mir_fixtures/drop_order.rs

./target/debug/compiler-lab validate snapshots \
  --out runs/snapshot-charon \
  capture --producer charon \
  --charon /nix/store/…-charon-0.1.184/bin/charon \
  --source src/validation/mir_fixtures/drop_order.rs
```

A snapshot records the schema version, the source BLAKE3 hash, and the producer identity. Charon snapshots record `charon_version`. Only Charon `0.1.x` encodes are accepted.

The `verus` producer runs the Verus front end with `--no-verify` and reads one VIR stage.

```sh
./target/debug/compiler-lab validate snapshots \
  --out runs/snapshot-verus \
  capture --producer verus \
  --verus bin/verus \
  --vir-stage vir \
  --source probe.rs
```

`--vir-stage` selects `vir`, `simple`, `poly`, or `sst`. A missing stage returns `unverified`. `--vstd` keeps the Verus standard library. Without it, the producer adds `--no-vstd`.

The MIR producer replaces absolute source paths with `<source>`. The Charon producer keeps local crate functions only. The Verus producer masks source spans and rustc local IDs. Numeric Charon item IDs and source locations become placeholders. These values change when an unrelated function appears.

`churn` captures one Rust corpus with two Charon binaries. `churn-verus` does the same for two Verus binaries, with one VIR stage.

```sh
./target/debug/compiler-lab validate snapshots \
  --out runs/snapshot-churn \
  churn-verus --corpus corpus/ \
  --before-verus bin/verus-0.2026.07.12 \
  --after-verus bin/verus-0.2026.10.18 \
  --vir-stage vir
```

Both modes report every unstable function. One report also records the first difference.

### Verus ecosystem adapters

`ecosystem` drives pinned external runners. It does not encode proofs.

```sh
./target/debug/compiler-lab validate ecosystem \
  --out runs/ecosystem-verdicts \
  --timeout-ms 3600000 \
  verdicts --vermilion-root path/to/vermilion \
  --python /usr/bin/python3

./target/debug/compiler-lab validate ecosystem \
  --out runs/ecosystem-specs \
  specs --spec-check path/to/verus-spec-check

./target/debug/compiler-lab validate ecosystem \
  --out runs/verus-corpus \
  corpus --corpus verified-src/ --verus bin/verus
```

`verdicts` runs Vermilion `scripts/run_differential.py`. That script already compares Verus and Lean verdicts. The command records its identity and exit code.

The Lean lane needs these prerequisites:

```sh
# Lean 4.33.0 through elan
curl -fL -o elan.tar.gz \
  https://github.com/leanprover/elan/releases/latest/download/elan-aarch64-apple-darwin.tar.gz
tar -xzf elan.tar.gz -C ~/.elan/bin
~/.elan/bin/elan-init -y
~/.elan/bin/elan toolchain install leanprover/lean4:v4.33.0
~/.elan/bin/elan default leanprover/lean4:v4.33.0

git clone https://github.com/ilyasergey/vermilion.git
cd vermilion
PATH=$HOME/.elan/bin:$HOME/.cargo/bin:$PATH ./scripts/build.sh
```

The build downloads the pinned Mathlib cache. It uses about 8 GiB on disk. The verdict command inherits `PATH`. Put `~/.elan/bin` and `~/.cargo/bin` on that path before the command runs.

`specs` runs `cargo test` in a `verus-spec-check` project. That project supplies property, fuzz, model-check, and mutation harnesses.

`corpus` runs `verus --no-verify --crate-type=lib` on each Rust source. It records accepted and rejected sources. It skips `target`, `.git`, and `generated` directories. A rejected source fails the command.

A missing checkout, script, manifest, or binary produces `unavailable` with exit `1`.

```sh
./target/debug/compiler-lab validate snapshots \
  --out runs/snapshot-diff \
  diff --before runs/snapshot-before/snapshot.json \
       --after runs/snapshot-after/snapshot.json
```

`diff` reports added, removed, and changed functions. A changed function records the first different line.

`churn` captures one Rust corpus with two Charon binaries. It reports every unstable function.

```sh
./target/debug/compiler-lab validate snapshots \
  --out runs/snapshot-churn \
  churn --corpus corpus/ \
  --before-charon bin/charon-0.1.184 \
  --after-charon bin/charon-0.1.218
```

Snapshots use schema `1`. Unknown fields and unsupported schema versions fail the command. A valid diff always exits `0`. An IR difference is evidence, not a failure.

### External translation pipeline

`pipeline` reuses Charon and Eurydice. It does not contain a Rust to C translator. It generates probe functions, translates them, compiles C at O0 and O2, and compares results with rustc.

```sh
./target/debug/compiler-lab validate pipeline \
  --charon bin/charon \
  --eurydice bin/eurydice \
  --glue-header include/eurydice_glue.h \
  --cases 1 \
  --out runs/pipeline
```

A missing binary produces `unavailable` with exit `1`. The command uses no substitute tool. It records the Charon and Eurydice hashes, rustc hash, and generated C hash.

The probe subset uses wrapping arithmetic, branches, and bounded loops. It cannot panic. Eurydice makes no guarantee for Rust programs that panic.


### Front-end provenance

`provenance` links one fingerprint per function across the Verus VIR layer and the Charon LLBC layer. It does not encode proofs.

```sh
./target/debug/compiler-lab validate provenance \
  --out runs/provenance \
  records --corpus corpus/ --verus bin/verus --charon bin/charon
```

The command also compares two toolchain cells and two corpus versions.

```sh
./target/debug/compiler-lab validate provenance \
  --out runs/provenance-attrib \
  attrib --corpus corpus/ --after-corpus corpus-next/ \
  --before-verus bin/verus-old --after-verus bin/verus-new \
  --before-charon bin/charon-old --after-charon bin/charon-new
```

Each function gets one change label:

| Label | Meaning |
| --- | --- |
| `proof-front-end` | Only the VIR fingerprint changed. |
| `executable-front-end` | Only the LLBC fingerprint changed. |
| `both-front-ends` | Both fingerprints changed. |
| `source-and-front-end` | The source and at least one fingerprint changed. |
| `source` | Only the source text changed. |
| `added` or `removed` | The function exists in one cell only. |
| `producer-nondeterminism` | The source is identical but a fingerprint changed. |

The report also names the first changed token, for example `297: ReadPlace -> Binary`. Known producer metadata fields do not enter the fingerprint. The list holds these fields:

```
:async_ret  :hidden  :extra_dependencies  :ret
:outer_ret  :inner_ret  :ens_has_return
:unwind_spec  :atomic_update
:exec_assume_termination  :impls_cannot_extend_spec  :is_drop
```

A new producer field needs an explicit list entry.

A source can use `verus!` syntax. Charon then records an LLBC error for that source. The VIR layer remains comparable. A source with no accepted front end fails the command.

Mutation coverage uses a `verus-spec-check` project. The project must contain the same function leaf names as the corpus. Pass one project per cell.

```sh
./target/debug/compiler-lab validate provenance \
  --out runs/provenance-mutation \
  attrib --corpus corpus/ --after-corpus corpus-next/ \
  --before-verus bin/verus --after-verus bin/verus \
  --before-charon bin/charon --after-charon bin/charon \
  --before-spec-project project-before/ \
  --after-spec-project project-after/ \
  --mutation-target-dir project-before/target
```

The mutation harness prints killed and total mutants per function. `guarded-drift` means no mutant survived. `blind-spot` means at least one mutant survived.

The provenance record still reports cross-verifier verdicts as `unavailable`. The Vermilion differential measures its own corpus. It has no per-function mapping yet. Use `validate ecosystem verdicts` for the whole corpus.

### Cross-oracle mutant matrix

`oracle-matrix` asks three oracles about each body mutant. The mutant bodies come from `verus-spec-check`. The oracles are the runtime property harness, the pinned Verus SMT verifier, and the Vermilion Lean backend. The command does not write a mutator, an SMT encoding, or a Lean encoder.

```sh
./target/debug/compiler-lab validate oracle-matrix \
  --out runs/oracle-matrix \
  --min-free-mib 128 --max-storage-mib 4096 --timeout-ms 180000 \
  --spec-project project/ --vermilion-root path/to/vermilion \
  --cross-verus path/to/old/rust_verify --limit 512
```

The command needs a `verus-spec-check` project and a built Vermilion checkout. The project runs `cargo test --lib --no-run` with `VERUS_SPEC_CHECK_PRINT_EXPANSION=1`. The command parses that printed expansion. It also copies the project, strips the `#[vcheck` lines, and adds runtime probes. Each probe calls the generated `__vcheck_mutant_run_<index>_<function>` runner.

Each mutant receives one runtime outcome and two prover verdicts:

| Verdict | Meaning |
| --- | --- |
| `pass` | The prover accepted the mutant. |
| `fail` | The prover rejected the mutant. |
| `unknown` | Lean automation could not close the goal. |
| `unsupported` | The Vermilion adapter refused the construct. |
| `translation` | The Vermilion translation stopped before Lean. |
| `error` | The command or tool failed. |

`unknown` is not a false verdict. Vermilion leaves a failed automation goal as `sorry`. The command reads that message. A `pass` or `fail` needs a closed obligation.

`both-accept` names a surviving mutant that both provers accept. The report marks a runtime kill that both provers accept as `proof-blind-spot`. A cross-version column records a second Verus binary. The summary counts each row where the two Verus verdicts differ.

`runtime-evidence.json` retains concrete inputs, clause-evaluation witnesses, property failures, and the upstream runner's counterexample. Each record binds its contract, source, dependencies, executable, and tool identities. Missing evidence remains explicit.

Replay one recorded witness:

```sh
./target/debug/compiler-lab validate oracle-matrix \
  --out runs/oracle-replay --timeout-ms 180000 \
  --replay runs/oracle-matrix/runtime-evidence.json \
  --witness witness-identity
```

Replace `witness-identity` with a recorded identity. Retain the runtime project and its executable. Replay repeats the deterministic proptest ChaCha prefix and checks the exact input, attempt, property event, and outcome.

Property reach means clause evaluation. Implication engagement remains unmeasured. A surviving mutant does not establish the property.


The Lean lane needs Lean 4.33, Lake, and the built Vermilion checkout. Put `~/.elan/bin` and `~/.cargo/bin` on `PATH`. The Vermilion build uses about 8 GiB on disk. Pass `--rust-toolchain` when the pinned checkout uses another Rust version.

### External proof repair

`repair` drives ExVerus as a separate program. It does not generate proofs itself. ExVerus runs its counterexample-guided repair. The command then checks every new repaired file with a pinned Verus binary and the Vermilion Lean runner.

Use `--originals` to supply a caller-owned manifest. Paths are relative to that manifest. Each task names its original source and an optional acceptance harness:

```json
{
  "schema": 1,
  "tasks": {
    "task-name": {
      "source": "original.rs",
      "harness": "acceptance.rs",
      "postcondition_style": "native"
    }
  }
}
```

`postcondition_style` defaults to `native`.
Set it to `legacy` for old mutable-reference postconditions.
The field is optional in each original task and each corpus case.
The checker binds the setting to the contract identity.
Legacy mode adds Verus's compatibility attribute only to the checked source.
Frozen input files remain unchanged.


Proof-only repair is the default. The checker freezes contracts, specification definitions, original assertions, and caller harnesses before ExVerus starts. The upstream Lynette parser compares executable code.

Use `--allow-implementation-repair` to change executable code with a frozen harness. Contracts, specification definitions, and original assertions must remain unchanged. The checker freezes each original assertion's scope and previous statements. It verifies the candidate with the original harness.

The assertion-context comparison excludes loop proof clauses.
It still preserves loop guards, bindings, and executable statement prefixes.


```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair --timeout-ms 3600000 \
  run --exverus-root path/to/exverus \
  --rust-verify path/to/exverus/.verus-checkout/source/target-verus/release/rust_verify \
  --vermilion-root path/to/vermilion \
  --originals original-tasks.json \
  --model gpt-4o --source CLEANED_VB --debug
```

ExVerus needs its own setup. Follow the ExVerus README. Use Python 3.12 because `tiktoken` fails on Python 3.14. The pinned Verus release needs Rust 1.88.0. The Lynette parser needs a separate build.

```sh
git clone --depth 1 --recurse-submodules --shallow-submodules \
  https://github.com/claudeyj/exverus.git
cd exverus
~/.local/bin/uv sync --python 3.12

curl -fL -o verus.zip \
  https://github.com/verus-lang/verus/releases/download/release/0.2025.07.12.0b6f3cb/verus-0.2025.07.12.0b6f3cb-arm64-macos.zip
unzip -q verus.zip -d ../verus-2025
rustup toolchain install 1.88.0-aarch64-apple-darwin --profile minimal
cargo build --manifest-path \
  verus-proof-synthesis/utils/lynette/source/Cargo.toml

export PATH="$PWD/../verus-2025/verus-arm64-macos:$HOME/.local/bin:$PATH"
export VERUS_PATH="$PWD/../verus-2025/verus-arm64-macos/verus"
export VERUS_ROOT="$PWD/../verus-2025/verus-arm64-macos"
export LYNETTE_PATH="$PWD/verus-proof-synthesis/utils/lynette/source/target/debug/lynette"
export OPENAI_API_KEY=...
source ./setup.sh
uv run vinv check --strict
```

The Verus directory must be on `PATH`. ExVerus finds `verus` with `shutil.which`. A bare `VERUS_PATH` is not sufficient. The command inherits this environment. Add `uv` to `PATH` or pass `--uv path/to/uv`.

Set `VERUS_ROOT` to the external tool's Verus release. Another root can select an incompatible `vstd` library.

An API key and an omp Codex OAuth credential are not interchangeable. The Codex smoke run used a temporary local Chat Completions adapter and `AUTOVERUS_CONFIG_FILE`. That adapter sent requests to the Codex subscription endpoint, not `api.openai.com`.

`run` and `recheck` accept a candidate only with all six checks:

| Check | Evidence |
| --- | --- |
| Frozen obligations | Original contracts, specification definitions, assertions, and harnesses remain intact. |
| Executable policy | Lynette accepts proof-only edits, or the caller selects implementation repair with a frozen harness. |
| External result | ExVerus reports `verification_pass`. |
| Native Verus | The pinned `rust_verify` accepts the candidate with `--no-cheating`. |
| Lean proof | The Vermilion runner closes every obligation. |
| Assumption audit | Lean compiles generated modules and audits each theorem against `propext`, `Classical.choice`, and `Quot.sound`. |

An unresolved goal produces `unknown`, not a counterexample. The report separates contract rejection, unsupported constructs, checker errors, and accepted proofs. No unresolved proof receives acceptance.

The command considers only repair status files written after it started. ExVerus caches old results. The command needs `rustup` and `lake` on `PATH`. Use `--verus-z3` when the Verus installation has no sibling Z3 binary.

The checker copies source, scripts, and local build products into a private workspace. An OS sandbox blocks network access and writes outside the candidate case. Shared dependencies remain read-only.

ExVerus can write only its results, uv cache, and isolated temporary directory. The launcher uses `uv run --no-sync` to keep its existing environment read-only.


`checker.json` binds artifacts, tool versions, environment, proof support, and the assumption policy. Candidate claims bind original source, preserved obligations, checked source, harness, and checker hashes. Normalized VIR fingerprints remain separate.

After a successful native audit, the command records `claim.lean_audit.proof_provenance`.
Its path is relative to the candidate case.
Its BLAKE3 digest covers the exact `proof-provenance.json` bytes.

Native Lean extracts declaration references from checked types and available proof bodies.
The graph keeps type edges, body edges, module ownership, and each root's axiom closure separate.
It retains Rust spans, assertion IDs, theorem names, and statement hashes from the obligation manifest.

Graph identities bind the case, checker, checked source, manifest, extractor, and compiled modules.
Generated module snapshots and available companion files remain under the case's `proof-modules/` directory.
Trusted library modules reuse checker artifact hashes.
Case-scoped identities separate reused declaration names.
Read-only snapshots preserve earlier proofs after shared cache changes.

Provenance status is `complete`, `partial`, or `unavailable`.
Missing references, unavailable expected bodies, or unresolved modules prevent complete status.
Provenance failure does not change proof acceptance.
Unproved cases do not receive proof graphs.

Edges record `Expr.const` references, not premise necessity or all structural kernel dependencies.
Local premise binders are not global axioms.
This feature does not add Verus proof certificates.

Shared sequence lemmas cover positivity, prefixes, final elements, and complete prefixes.
Signed-integer lemmas cover range widening and casts.
These lemmas reuse Vermilion and Lean libraries.

The checker applies a recorded Vermilion patch inside its private workspace.
Its first proof attempt normalizes range predicates and conditionals, but preserves folded spec-function applications and machine clips.
The existing rewrite strategy follows only if that attempt fails.
The patch preserves theorem statements, hashes, and proof budgets.

A bounded `seq_updates` attempt reuses existing sequence-update equations before general proof search.
It excludes quantified element-range hypotheses from that attempt.
A failed attempt restores the original context.

A bounded `seq_reflection` attempt proves reflected sequence indices from three regions.
It reuses existing index equations and reduces remainders only after interval checks.
The theorem statements and proof budgets remain unchanged.

A bounded `seq_push` attempt separates a sequence predicate into its old prefix and final element.
It reuses sequence index equations and a guarded integer-division identity.
Division needs a nonnegative numerator below the modulus and a positive divisor.

Before the hypothesis-count check, the ladder removes exact duplicate propositions.
The node cap still measures the complete original context.
The hypothesis cap and proof budgets stay unchanged.



The checker also applies a recorded adapter patch and compiles it before identity capture.
It supports leading, unconditional loop-head reference resolutions only when the reference stays unchanged.

A private Verus source copy exposes the existing assignment-analysis API.
The adapter checks loop-local mutations with that API.
It rejects target aliases, reference rebinds, returned-reference prophecies, unsupported destinations, and unknown effects.
It accepts disjoint reference copies and mutable calls.

The existing loop-exit resolution rule remains unchanged.

The adapter build uses the Verus checkout's Rust toolchain and cached Cargo dependencies.
It runs offline in the checker sandbox.

The adapter evaluates integer-bound operators for literal widths 8, 16, 32, 64, and 128.
It reuses existing integer literals without a new IR form or Lean axiom.
Symbolic widths and other widths cause refusal.

Word-sized bounds use the existing fixed 64-bit integer model.
The adapter rejects explicit 32-bit word-bound expressions.
A default symbolic architecture selects the 64-bit specialization, not a proof for both architectures.
The checker records this scope and the bound-operator patch.


Conditional prefix equalities use grind patterns, not global simp rewrites.
Global prefix simplification can block recursive spec equations.
Lean smoke proofs cover the shared lemmas and their boundary cases.
Native assumption audits reject `sorryAx` and every axiom outside the policy.

The host OS, dynamic loader, native tools, and reused semantics remain trust assumptions. Source-level repair acceptance is not a native-binary or compiler-correctness proof.


To recheck an existing ExVerus run, skip the external program:

```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair-recheck --timeout-ms 180000 \
  recheck --results-dir path/to/exverus/results/pipeline_debug/gpt-4o/CLEANED_VB \
  --rust-verify path/to/rust_verify --vermilion-root path/to/vermilion \
  --originals original-tasks.json --lynette path/to/lynette
```

A missing ExVerus checkout, `uv`, Verus binary, Vermilion checkout, `rustup`, or `lake` produces `unavailable` with exit code 1. The command writes the exact missing item.

#### Fixed repair corpus

`repair corpus` checks a fixed manifest through the same acceptance gate.
It does not generate candidates or call a model.

```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair-corpus --timeout-ms 3600000 \
  --min-free-mib 64 --max-storage-mib 2048 \
  corpus --manifest tests/fixtures/repair-corpus/manifest.json \
  --exverus-root path/to/exverus \
  --rust-verify path/to/rust_verify \
  --vermilion-root path/to/vermilion --lynette path/to/lynette
```

The manifest selects two saved generated candidates, nine published references, and eight synthetic controls.

Its domains cover arithmetic, Booleans, sequences, loops, early returns, and mutable references.
Each source, candidate, and external status record has a pinned BLAKE3 identity.

The ExVerus source revision is `4e513a1c49e8ba0731a4e23b3b9fe4e20662cd8c`.
That revision does not contain the two local pipeline outputs.
Preserve their Rust files and status records at the manifest paths.
External source files do not enter the tracked corpus because their redistribution terms are unclear.

The command rejects missing or changed artifacts before the checker starts.
It freezes all input snapshots and original obligations, then uses one isolated checker for the complete set.
`corpus.json` records the frozen inputs.
`report.json` separates saved candidates, references, synthetic controls, and verdict classes.

Saved candidates need real ExVerus success records.
Published references and synthetic controls do not claim ExVerus success.
Only the saved `sum_negatives` candidate records a counterexample-repair phase.
The saved Diffy candidate records initial-generation success.

The baseline passes only when all declared control outcomes match and no checker error occurs.
It does not mean every candidate has a proof.
Unresolved proofs remain `unknown`, and unsupported cases remain unaccepted.

The manifest records `proved` for both saved candidates and all nine published references.
Their source bytes, contracts, and executable bodies remain unchanged.

The array-copy reference checks length and element preservation after vector construction and repeated `push` calls.
This case needs no verifier or proof-library changes.

The concatenation reference checks two-source indexing, branch-dependent values, and `usize::MAX`.
It uses the same frozen-contract acceptance gate.


The append reference checks prefix preservation, the final element, and an 8-bit modulo counter.
The shared `last_push` lemma reuses existing sequence length and index facts.

The split reference checks two subrange equalities after separate loops and a tuple return.
Proof search reuses the existing `Vermilion.Seq.subrange_push` theorem.

The conditional-average reference checks three Boolean branches, unsigned division, and prefix preservation through a mutable vector.
Shared push-prefix support proves it without source, contract, or theorem-statement changes.

The all-elements-equal reference checks a quantified Boolean result, an early false return, and the final true result.
This case needs no verifier or proof-library changes.




Two controls prove legacy updated-value semantics and stable snapshots across disjoint mutable updates.
Five false claims remain `unknown` and unaccepted.
The contract-weakening control receives rejection before proof checks.


#### Harbor boundary

[Harbor](https://docs.harborframework.com/tasks/verifier) supplies agent trials and numerical rewards, not proof semantics.
It is not a dependency of the fixed corpus command.
A live-agent comparison can use Harbor as an external controller with a separate verifier environment.
That verifier must call the existing acceptance gate.


### Static RISC-V binary proof

`binary-proof` checks the upstream static `exit0` control through existing Rocq and Linux Process Semantics tools. It defines no instruction semantics.

```sh
container image pull --platform linux/amd64 \
  ghcr.io/theorem-labs/oss-fuzz-theorems-checker@sha256:cc9ae43a9f4b0dd59d7c8d30727d36e039bfe72a2a9f9c4a99c68e413037e902

./target/debug/compiler-lab validate binary-proof \
  --out runs/binary-proof --fetch \
  --runtime container --runtime-bin path/to/container \
  --timeout-ms 360000 --min-free-mib 128
```

Docker and an explicit checker command are alternative runtime routes. Use `--proofs-root` to reuse the pinned source bundle without a fetch. Use `--binary` to check a local copy against the pinned ELF hash.

The checker runs without network access in a digest-pinned image. It checks the exact theorem through upstream `oft.check.check_proof`, then executes upstream positive and negative proof controls.

The report binds the binary, statement, source bundle, build configuration, checker image, model commit, PyYAML dependency, and actual assumptions. A changed binary or statement receives rejection.

The theorem establishes termination in LPS under its launch, input, memory, and environment premises. Every execution exits with status 0 or 2. This is not a compiler-correctness proof.


### Tool identities

`tools` probes the reused binaries without a translation run.

```sh
./target/debug/compiler-lab validate tools \
  --charon bin/charon \
  --out runs/tools
```

Each report records the resolved path, BLAKE3 hash, version, and an exact error for a missing tool. Missing tools produce `unavailable` with exit `1`.

The command probes these names:

| Probe | Kind |
| --- | --- |
| `charon` | Binary |
| `eurydice` | Binary |
| `scylla` | Binary |
| `verus` | Binary |
| `vermilion` | Checkout directory |
| `lean` | Binary |
| `lake` | Binary |
| `z3` | Binary |

A version probe failure keeps the binary available and records the error.

### Validation Nix checks

The flake exposes the pinned validation toolchain and native checks:

```sh
nix build .#validation-toolchain
nix build .#checks.aarch64-darwin.validation --no-link --print-out-paths
nix build .#checks.aarch64-linux.validation --no-link --print-out-paths
nix build .#checks.aarch64-linux.debugger --no-link --print-out-paths
nix build .#checks.aarch64-linux.validation-gcc --no-link --print-out-paths
```

The `validation` check runs revisions, MIR validation, two conformance fixtures, the built-in corpus, and Wasmtime execution. The Linux `debugger` check runs the LLDB inspection inside the native Linux sandbox. The Linux `validation-gcc` check runs every matrix check with the cg-gcc backend.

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
case.c         Equivalent C source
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

The recorded compiler identity and the source filter use the cranelift-codegen package version. A dependency checkout that is a Git repository adds its revision to `VERSION`. LLVM names source files after the package directory, so the command removes such a revision before it filters files. Cache reuse also rejects a preserved mapping that has a different filter.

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

A bounded Linux campaign ran on `aspen1` with 32 vCPU from source `6a84af5`. It used seed `1`, 24-step cases, a 10 s process timeout, 128 reduction evaluations, 4096 MiB run storage, and 1024 MiB minimum free space.

| Result | Value |
| --- | ---: |
| Completed cases | 128 of 128 |
| Passing cases | 128 |
| Failed cases and coverage failures | 0 |
| Retained corpus cases | 3 |
| Baseline source entries | 11,390 |
| Covered source entries | 11,583 |
| Campaign wall time | 64.9 s |
| Cold instrumentation build | 33.8 s |
| Recorded storage use | 122.9 MB |

The command published the instrumented build to the shared cache. Evidence remains in `runs/aspen-guided-6a84af5/` and under `/var/tmp/compiler-lab-guided-6a84af5/source/runs/guided-6a84af5/` on `aspen1`.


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

The counter ignores a child directory that disappears before its directory iterator opens.
Other I/O errors still stop the command.
The guard rejects a missing or replaced run root.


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

`runs/` preserves current smoke evidence and results from earlier source revisions. Older repair entries use schema 1. Current repair checks use schema 2 with frozen obligations and native assumption audits:

| Check | Observed result |
| --- | --- |
| Tests | 224 library tests, 62 CLI tests, and two process integration tests passed. Five resource-dependent tests remain ignored. |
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
| `validation-final-revisions` | Internal query assertions passed with the pinned nightly. |
| `validation-final-matrix/mir` | MIR emit, validation, and optimized execution passed. |
| `validation-final-matrix/conformance` | Aggregates, enums, and generics fixtures passed at O0 and O2. |
| `validation-final-matrix/corpus` | The pinned workspace passed check, build, and test stages. |
| `validation-final-matrix/source-fuzz` | Forty mutation trials passed. A replay of a passing trial refused the run. |
| `validation-final-matrix/memory-miri` | Miri accepted four valid cases and rejected the invalid control. |
| `validation-final-matrix/memory-address` | AddressSanitizer accepted four valid cases and rejected the invalid control. |
| `validation-final-matrix/target-wasm2` and `target-native3` | Wasmtime and native host execution passed with hardware evidence. |
| `validation-final-matrix/target-missing-runner` | Emulator mode without a runner returned `unsupported`. |
| `validation-final-matrix/regression-control` | The diagnostic control reproduced as a deliberate control. |
| `validation-final-matrix/regression-refusal` | A source without the failure predicate returned `no_reproduced_failure`. |
| `validation-final-compiletest` | The pinned upstream suite passed at O0 and O2. |
| `compiler-lab-debugger-smoke` | The Linux LLDB check passed every breakpoint, frame, and local-value check. |
| `checks.aarch64-linux.validation`, `checks.aarch64-darwin.validation`, and `checks.aarch64-darwin.format` | Native validation and format checks passed. |
| `matrix-clif` | Every check passed for rustc and cg-clif in one matrix run. |
| `compiler-lab-validation-gcc` | Every matrix check passed for cg-gcc on Linux. |
| `c-lane` and `c-lane-boundary` | Eight seeded cases and two 256-step boundary cases passed through C at O0 and O2. |
| `c-lane-missing` | A missing C compiler returned `unavailable` with code 1. |
| `snapshot-before`, `snapshot-after`, and `snapshot-diff` | Two MIR snapshots retained three and four functions, and the diff reported the added function. |
| `snapshot-repeat-diff` and `snapshot-changed-diff` | A repeat source produced identical snapshots, and a changed body produced one changed function. |
| `snapshot-v2`, `snapshot-extra`, and `snapshot-empty` | Unsupported schema, unknown field, and empty source inputs returned code 2. |
| `all-lane-c` | Two cases passed with Rust, C, CLIF, and Wasm lanes together. |
| `tools-probe` | Charon 0.1.184 was available. Eurydice and Scylla were unavailable with exact errors. |
| `snapshot-charon-a`, `-b`, and `-diff` | Charon snapshots kept four and five functions. The diff reported only the added function. |
| `snapshot-charon-change` | A changed probe body produced one changed function at the changed constant. |
| `snapshot-churn` | One corpus source was identical at Charon 0.1.184 against the same binary. |
| `pipeline-unavailable` | A missing Eurydice binary returned `unavailable` with exit 1. |
| `snapshot-verus-a` and `-b` | One VIR function captured at Verus 0.2026.07.12. The diff reported the changed function. |
| `snapshot-verus-vstd` | A vstd probe captured three VIR functions. |
| `snapshot-verus-churn-fix` | One source was identical across the same Verus binary after token canonicalization. |
| `ecosystem-tools` | Verus was available. Vermilion, Lean, Lake, and Z3 were unavailable with exact errors. |
| `ecosystem-tools-lean` | Lean 4.33.0, Lake 5.0.0, Z3 4.12.5, and the Vermilion checkout were available. |
| `vermilion-differential` | Verdict parity was 191 of 191 cases. Failure-span agreement was 93 of 93. |
| Vermilion example | Lean verified all 3 obligations in `examples/m1-pipeline/simple.rs`. |
| `verus-corpus-pass` and `verus-corpus-fail` | One valid source passed. One malformed source failed the corpus command. |
| `ecosystem-verdict-unavailable` and `ecosystem-spec-unavailable` | Missing Vermilion and spec-check checkouts returned `unavailable` with exit 1. |
| `provenance-attrib-semantic` | Three functions stayed identical across Verus 0.2026.07.12 and 0.2026.10.18 after metadata normalization. |
| `provenance-source-semantic` | A source edit changed one function. Two functions stayed identical. |
| `provenance-scale` | Eight functions stayed identical across the same two Verus versions. |
| `provenance-scale-drift` | Eight source edits produced six `guarded-drift` and two `blind-spot` labels. |
| Mutation harness | The after revision killed 52 of 55 mutants. |
| `oracle-matrix` | All 51 generated mutants ran. Runtime killed 48 and survived 3. |
| Oracle verdicts | Verus rejected 48 mutants. It accepted 3 mutants. Lean closed 2 obligations and left 49 goals as `unknown`. |
| Cross Verus | Verus 0.2026.07.12 and the pinned 0.2026.07.20 fork agreed on every mutant. |
| `repair-unavailable` | A missing ExVerus checkout and missing `uv` produced `unavailable` with exit code 1. |
| `repair-recheck` | A synthetic ExVerus pass record around a known passing candidate was accepted. Verus and Lean both passed. |
| `repair-reject` | A synthetic ExVerus pass record around a known failing candidate was rejected. Verus failed and Lean left a goal open. |
| `repair-exverus` | The external ExVerus invocation started two tasks. The run stopped at the missing `OPENAI_API_KEY` and wrote no candidate. The command failed with exit code 1. |
| `repair-exverus-codex-complete` | Model: `gpt-5.6-sol` through the omp Codex login, external passes: 2, accepted: 0, rejected: 2, Lean `unknown`: 0. |
| `verusbench_diffy_brs1` repair candidate | Pinned Verus rejection: ambiguous mutable-reference postconditions, also rejected by the Lean front end. |
| `verusbench_mbpp_task_id_133` initial check | Pinned Verus pass, Lean termination proof did not close: `seq.dropLast.len < seq.len`. |
| `repair-sum-negatives-accepted` | Accepted: 1, rejected: 0, unknown: 0. Pinned Verus, all 19 Lean obligations, and native assumption audits passed. |
| `repair-policy-bound` | Six synthetic probes and two ExVerus candidates produced 1 acceptance, 4 contract rejections, 2 unsupported results, and 1 unresolved proof. |
| `repair-implementation-bound` | Implementation repair passed both provers and native assumption audits with a frozen acceptance harness. |
| `oracle-witness-smoke` | All 48 runtime kills retain counterexamples, with 49 clause-evaluation witnesses and 31 property-failure witnesses. |
| `oracle-property-final` | Replay reproduced the exact failed input, property event, runtime kill, and clause evaluation. |
| `binary-proof-final` | The pinned RISC-V ELF passed Rocq, with 4 positive controls and 5 negative controls. |
| `binary-proof-changed-elf` | A different ELF failed its pinned hash check before any kernel invocation. |
| Shared termination support | The recorded sequence termination goal passed with the shared positivity lemma and only the allowed Lean assumptions. |
| `repair-generator-isolated` | The restricted launcher reached ExVerus without a provider key. No candidate appeared, and trusted artifact hashes stayed unchanged. |
| `repair-corpus-verified` | Saved: 1 accepted, 1 unsupported. References: 1 accepted, 2 unsupported. Contract control rejected. Both declared controls matched. |
| Corpus identity control | A changed source hash stopped the command before proof checks with exit code 2. |
| `repair-corpus-stable-resolution` | Saved: 1 accepted, 1 unsupported. References: 1 accepted, 1 unknown, 1 unsupported. Contract control rejected, both declared controls matched. |
| Stable resolution controls | Verus and Lean accepted the valid final-state control and rejected its false counterpart, with unchanged mutable and checked-condition controls. |
| `repair-corpus-cell-2-sum-proved` | Saved: 1 accepted, 1 unsupported. References: 2 accepted, 1 unsupported. Contract control rejected, all 3 expected outcomes matched. |
| `cell_2_sum` acceptance | Pinned Verus, all 29 Lean obligations, and the native assumption audit passed with only permitted axioms. |
| Sequence-update controls | Eight Lean checks and two pinned Verus checks matched expected positive and negative outcomes. |
| `repair-corpus-complete` | Two saved candidates and three references accepted. All 10 expected outcomes matched, with no unsupported cases or checker errors. |
| External proof audits | All 125 Lean obligations across five external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Corpus compatibility controls | Valid legacy and disjoint-update claims passed, false claims stayed unaccepted, and contract weakening received rejection before proof checks. |
| Mutable-reference compatibility controls | Eight Lean checks and two pinned Verus checks matched expected positive and negative outcomes. |
| `repair-corpus-array-copy` | Two saved candidates and four published references accepted. All 11 expected outcomes matched, with no unsupported cases or checker errors. |
| Array-copy corpus audits | All 139 Lean obligations across six external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| `repair-corpus-array-concat` | Two saved candidates and five references accepted. All 12 expected outcomes matched, with no unsupported cases or checker errors. |
| Concatenation corpus audits | All 171 Lean obligations across seven external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Integer-bound controls | Correct bounds passed, false claims failed, and symbolic or unsupported widths received refusal. |
| Integer regressions | The architecture guard and six existing integer regressions matched their expected results. |
| `repair-corpus-array-append` | Two saved candidates and six references accepted. All 14 expectations matched, with no unsupported cases or checker errors. |
| Append corpus audits | All 195 Lean obligations across eight external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Final-element control | Both provers left the false final-element claim unaccepted as `unknown`. |
| `repair-corpus-array-split-final` | Two saved candidates and seven references accepted. All 15 expectations matched, with no unsupported cases or checker errors. |
| Split corpus audits | All 211 Lean obligations across nine external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Split statement preservation | All 16 split statement hashes stayed identical. Both source hashes remained unchanged. |
| Split build setup | The final run disabled the Cargo compiler cache after a storage-accounting error during adapter compilation. |
| Storage deletion race | The smoke produced 68 errors across 113,252 samples before the fix and zero errors across 101,082 samples after it. |
| Cache-enabled corpus | The complete corpus passed with an explicit Kache wrapper and no storage-accounting errors. |
| `repair-corpus-conditional-average` | Two saved candidates and eight references accepted, with all 17 expected outcomes matched. |
| Average corpus audits | All 241 obligations across ten external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Average preservation | All 30 statement hashes and both source hashes remained unchanged. |
| Boolean branch control | The false value in the false branch remained `unknown` and unaccepted. |
| Average regression controls | Eight Lean checks and two pinned Verus checks matched the expected positive and negative outcomes. |
| `repair-corpus-all-elements` | Two saved candidates and nine references accepted, with all 19 expected outcomes matched. |
| All-elements corpus audits | All 250 obligations across eleven external cases passed, with only `propext`, `Classical.choice`, and `Quot.sound`. |
| Early-return preservation | All nine new statement hashes and both source hashes remained unchanged. |
| Invalid early-return control | The true result from the mismatch branch remained `unknown` and unaccepted. |
| `repair-proof-provenance` | All 19 expectations matched, and all 13 accepted cases received complete graphs. |
| Proof graph roots | All 270 audited roots had source, module, and axiom identities. |
| Proof graph integrity | Graph and snapshot digests matched, and reused module names retained distinct snapshots. |
| Missing proof declaration | An absent declaration remained explicit without an invented proof node. |
| `lifecycle-rust-final` | All 24 expected results matched with `PATH=/nonexistent`, including a valid imported trace. |
| Rust lifecycle models | Safety and eventual return passed across all four stdout and budget configurations. |
| Rust counterexample | Repeated termination violated `AtMostOneSignal` with sixteen states and reproduced from saved inputs. |
| Rust trace conformance | All ten completed native scenarios passed. |
| Rust negative controls | All seven invalid or incomplete traces received rejection. |
| Rust lifecycle artifact integrity | All 155 artifact hashes and twelve compiled source snapshots matched. |
| Rust lifecycle failure boundaries | Invalid imports, worker timeouts, and storage limits returned exit code 1. |
| Strict trace input controls | Unknown fields, unsupported schemas, oversized inputs, and excess events returned exit code 1. |
| Default process compatibility | Two fresh Rust and CLIF comparison cases passed. |
| Nix lifecycle package check | Package build and all 23 installed lifecycle checks passed. |
| Installed sandbox controls | All ten filesystem and TCP controls passed with the unchanged sandbox policies. |
| Storage diagnostic races | Both regression tests passed after diagnostics moved before budget breaches, with all assertions unchanged. |
| Nix repair protocol check | All 36 installed model and trace controls matched their expected results. |
| Repair acceptance model | Six properties passed across 1,280 states in the finite model. |
| Unsafe acceptance control | The checker found a two-state counterexample to `AcceptedRequiresFrozenClaims`. |
| Concrete repair acceptance | All 19 corpus expectations matched, with 13 accepted cases, five unknown results, and one rejected contract. |
| Recorded repair traces | All 55 checks passed with `PATH=/nonexistent`, including 19 concrete acceptance or rejection traces. |
| Changed repair traces | Missing audit, unknown Verus, changed candidate, and changed claim received rejection. |
| Repair protocol artifact integrity | All 231 artifact hashes and twelve compiled source snapshots matched. |
| Repair protocol failure boundaries | Invalid imports, malformed inputs, worker timeouts, and storage limits returned exit code 1. |
| Cache models | Seven properties passed across 583 executable states and 548 library states. |
| Stale-reuse control | A sixteen-state counterexample reproduced the input-identity failure. |
| Live cache scenarios | All 56 observations passed across two compiler versions, source edits, dependency edits, and both daemon restarts. |
| Failed-build controls | Five expected build failures stayed failed and ten initial or recovery builds passed. |
| Old artifact controls | Three failed requests retained old output snapshots without a successful publication. |
| Cache trace conformance | All 117 checks matched with `PATH=/nonexistent` across 108 real traces and 167 native requests. |
| Changed cache traces | Stale source, dependency, compiler, configuration, and epoch identities received rejection. |
| Cache evidence integrity | All 1,221 artifact hashes and twelve compiled source snapshots matched. |
| Cache failure boundaries | Unknown fields, unsupported schemas, excess events, incomplete traces, oversized inputs, worker timeouts, and storage limits returned exit code 1. |
| Nix cache protocol check | All four installed model and replay checks matched. |
| Cache compatibility | The revision matrix and two Rust/CLIF comparison cases passed. |
| Nix package rebuild | Package and all 63 installed protocol checks passed with native descendant fixtures. |
| Descendant cancellation control | A killed shell delay emitted a false marker. The native Rust probe did not emit it. |

Cache evidence: [`runs/cp-complete/report.json`](runs/cp-complete/report.json) and [`runs/cp-complete/integrity.json`](runs/cp-complete/integrity.json).

The reduction smoke tests used isolated injected faults, not discovered compiler bugs. Verification removed those temporary sources and executables after it recorded the results. Reports and source snapshots remain available, but verification removed completed per-run build caches.

Native execution covers the host ISA only. The generated case language contains scalar integer operations, branches, and bounded loops. Generated-case campaigns do not accept arbitrary CLIF or Rust source. The self-test accepts this tool's source checkout. This tool does not reproduce the complete CLIR research framework.

## Sources

- [Formal verification article](https://www.anthropic.com/research/formal-verification): Fixed claims, external proof generation, independent checks, and proof-library reuse.
- [OSS Verify proofs](https://github.com/theorem-labs/oss-verify-proofs): Exact binary statements, Rocq proofs, checker controls, and trust assumptions.
- [Linux Process Semantics](https://github.com/theorem-labs/rocq-linux-process-semantics): The reused RISC-V Linux process model.
- [Stateright](https://github.com/stateright/stateright): Native Rust finite-state model checks and acyclic eventual-return properties.
- [Miri](https://github.com/rust-lang/miri): Rust execution checks under an explicit memory model.
- [Kani](https://model-checking.github.io/kani/): Bounded symbolic verification of Rust programs through CBMC.

- [CLIR paper](https://arxiv.org/html/2606.26977): SSA structure, live data dependencies, and differential compiler tests.
- [Cranelift](https://cranelift.dev/): IR construction, interpretation, and native compilation.
- [ra-jit](https://github.com/indexable-inc/ra-jit): Rust compiler daemon adapter.
- [rustd](https://github.com/DioxusLabs/rustd): Rust compiler daemon adapter.
- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov): Compiler instrumentation and coverage export.
- [llvm-cov](https://llvm.org/docs/CommandGuide/llvm-cov.html): Source-based coverage report format.
- [rustc_codegen_cranelift](https://github.com/rust-lang/rustc_codegen_cranelift): Rust MIR through Cranelift.
- [rustc_codegen_gcc](https://github.com/rust-lang/rustc_codegen_gcc): Rust MIR through GCC and libgccjit.
- [Wasmtime](https://docs.wasmtime.dev/): Explicit Cranelift and Winch strategies for Core Wasm.

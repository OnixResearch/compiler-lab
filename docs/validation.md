# Compiler validation

[Documentation index](index.md)

Topics: [Selection](#command-selection) · [Reports](#reports) · [Compiler checks](#compiler-checks) · [Protocols](#finite-protocols) · [Targets](#targets) · [Snapshots](#snapshots) · [Tools](#tools-and-shells)

## Command selection

Run examples from the repository root.
Build the CLI first with `cargo build --locked` in the project shell.
Each output directory must be new.
Paths under `runs/` identify new outputs, not supplied evidence.

| Command after `validate` | Evidence |
| --- | --- |
| `revisions` | Ordered source edits with clean and retained compiler state |
| `cache-protocol` | Finite cache models, recorded revisions, and native schedules |
| `mir` | MIR emission, validation, and optional execution comparisons |
| `conformance` | Semantic fixtures or a pinned upstream suite |
| `regression` | Exact saved failure predicates |
| `corpus` | Pinned project check, build, and test outcomes |
| `build-system` | Optional builders versus Cargo. See [build systems](build-systems.md). |
| `debugger` | LLDB breakpoints, values, and frames |
| `source-fuzz` | Compile-only source mutations |
| [`guard-memory`](#guarded-memory-observations) | Guarded-load hoisting with a finite cache observer and replayable witness |
| [`clif-checker`](#checked-native-clif-compilation) | Native allocation checks, spill/reload work, damaged-allocation controls, and retained replay |
| [`elf-facts`](#bounded-elf-facts) | Retained ELF parsing, reviewed queries, independent header checks, and replay without loader execution |
| `memory` | Miri or AddressSanitizer before native comparison |
| [`adapter-conformance`](#native-tool-adapter-conformance) | Native-tool adapter checks with explicit limits |
| [`wasm2c`](proof-workflows.md#wasm2c-translation-setup) | Exact Wasm modules through wasm2c C at O0 and O2 |
| [`json-schema`](#compare-json-schema-generated-rust-with-an-independent-validator) | typify output checked with an independent schema validator |
| [`sql-rust`](#compare-generated-sql-query-rust-with-sqlite) | Generated query Rust compared with SQLite |
| [`hermetic-llvm`](#compare-a-host-and-pinned-llvm-toolchain) | Host and pinned clang IR, object, link, and output comparison |
| [`jvm`](#compare-native-rust-with-the-jvm-codegen-backend) | Native Rust and JVM backend conformance fixtures |
| `target` | Compile-only, native, Wasmtime, emulator, or SSH evidence |
| [`relibc`](#relibc) | Host-libc and static relibc comparisons with concrete C checks. |
| [`relax`](#relax-scalar-comparisons) | Scalar cases under the pinned Relax host, compared with the evaluator and rustc |
| [`relax-live`](#relax-live-update-scenarios) | Rust counterparts of Noble live-update scenarios under one Relax process |
| [`hardware`](#hardware) | Versioned hardware contracts and supplied evidence receipts |
| [`rtl-equivalence`](#combinational-rtl-admission) | External combinational RTL with simulation and SAT equivalence |
| [`rtl-protocol`](#sequential-protocol-checks) | Single-clock ready/valid and FIFO transition contracts at a finite bound |
| [`rtl-synthesis`](#synthesized-netlist-measurements) | Generic Yosys synthesis, retained-netlist simulation, and SAT equivalence |
| [`rtl-comparison`](#synthesis-comparison-under-one-key) | Admitted synthesis measurements ranked under one comparability key |
| [`semantic-coverage`](#semantic-trace-and-input-witnesses) | Budgeted input-witness search and retained semantic traces |
| [`self-profile`](benchmarking.md#attach-rustc-self-profiles) | Retained rustc self-profiles and exclusive query summaries |
| [`mca`](#assembly-cost-estimates) | One retained block with modeled cycles and a separate observed process time |
| [`incremental`](benchmarking.md#compare-nightly-incremental-edits) | Repeated small-edit rebuilds across frontend job counts |
| [`process-net`](#process-networks) | Two processes, ordered channels, capacity deadlock, and a compiled net |
| `matrix` | Selected checks across rustc, cg-clif, and cg-gcc |
| `snapshots` | Function-level MIR, LLBC, and VIR snapshots |
| `tools` | Tool identities without translation |
| `lifecycle` | Finite process models and observed traces |
| `isolation` | Installed filesystem and network probes |
| `repair-protocol` | Finite acceptance models, verifier event traces, and the production admission refinement |
| `kani`, `terrane` | See [formal verification](formal-verification.md). |
| `assembly-proof`, `wasm-proof`, `riscv-proof`, `verus-artifact` | See [formal verification](formal-verification.md). |
| `wasm-proof` on a refused case | `unsupported` at once with the named rule, and no kernel runs |
| `binary-proof`, `statement-audit`, `llvm-translation` | See [formal verification](formal-verification.md). |
| [`llvm-pair`](#caller-supplied-llvm-pairs) | Caller-supplied LLVM IR pair admission under one versioned relation |
| [`optimization-pilot`](#retained-optimization-pilot) | Producer graph rewrites, graph-to-LLVM claims, Alive2 relations, and pinned native artifacts as separate claim edges |
| [`mm0-certificate`](formal-verification.md#mm0-certificate-admission) | Caller-frozen MM0 certificate admission with the pinned parser-enabled `mm0-c` and required controls |
| `ecosystem`, `pipeline`, `provenance`, `oracle-matrix`, `repair` | See [proof workflows](proof-workflows.md). |
| [`repair-semantics`](proof-workflows.md#semantic-non-regression) | A repair-policy manifest over a finite codec domain with eight controls |
| `pipeline` without Charon, Eurydice, or a C compiler | `unavailable` with one error per missing tool |
| [Isabelle session](#isabelle-session) | Extracted Isabelle Wasm interpreter on one retained integer module |
| [x4c cohort](#x4c-shift-cohort) | Pinned P4-to-Rust shifts with an independent model and a mutant control |
| [Soteria laws](#soteria-law-checks) | Pinned iddqd laws under the Soteria symbolic executor |
| [egglog pilot](#egglog-expression-pilot) | Pinned e-graph rewriting over a small wrapping-u64 corpus |
| [egglog over Noble](#egglog-over-a-noble-graph) | Constant folding over three retained Noble graphs with Alive2 |
| [egglog over a Case](#egglog-over-a-case) | Schema-1 scalar rewriting with clif replay |
| [egglog reduction](#egglog-reduction) | A model-predicate reduction experiment |

## Reports

Commands retain `request.json`, `report.json`, compiler identities, toolchain identities, storage records, and command archives.
Read the report and each stage before you interpret a process exit.

| Exit | Meaning |
| --- | --- |
| `0` | The command's acceptance conditions pass |
| `1` | A check failed, remained unverified, or lacked a tool |
| `2` | Invalid arguments or a command error |

The `Validation:` line shows the `outcome` label from `report.json` when present.
For a report without an outcome label, `passed: true` prints `pass` and `passed: false` prints `fail`.

A missing optional tool produces `unavailable`.
A tool that exists but cannot start also produces `unavailable`, with the start failure in the report.
The command does not substitute another tool.
An `unverified` result does not establish a compiler defect.
Inspect archived stdout, stderr, identities, timeout records, and storage records.
Keep control failures separate from candidate defects.
Preserve complete outputs for replay.

The final storage check measures usage once after the first write of `report.json` and before the write of `storage.json`.
If a storage limit stops the run, the used and free byte counts in `storage.json` match the counts in the error.

If the final storage check fails, `passed` is `false`. The top-level `outcome` and `detail` describe the storage failure.
If the validation check also failed, `before_storage_check` keeps its original `outcome` and `detail` fields when present.

Common defaults select Rust `1.99.0`, a 30,000 ms process timeout, 2,048 MiB maximum storage, and 1,024 MiB minimum free space.
`--timeout-ms` accepts 1 through 3,600,000.
Use `--max-storage-mib` and `--min-free-mib` for storage limits.
These limits do not create an OS sandbox.

## Compiler checks

### Ordered revisions

`revisions` compiles complete source snapshots.
It compares non-incremental builds with clean and retained rustc incremental state.
`--sequence` accepts schema 1 JSON with an expected program result or compiler error.
Revision reports use schema 2.
Sequence inputs and cache traces use schema 1.

Expected stdout and stderr use exact UTF-8 bytes.
Lossy display text cannot satisfy either expectation.
An expected nonzero program exit remains eligible when both streams and the exit code match.

For a compiler error, set `expected` to `{"crate":"probe","code":"E0583","file":"probe/src/main.rs"}`. The `file` field is optional.
The named crate must produce the requested rustc error without an output artifact. If you specify a file, a primary span must match.

The lane retains the rejected build. It does not execute a program for that revision. Daemon builds do not support this expectation.
Run the [module rename sequence](../src/validation/revision_fixtures/module-rename.json) with all three cache modes:

```sh
./target/debug/compiler-lab validate revisions \
  --sequence src/validation/revision_fixtures/module-rename.json --out runs/revision-rename
```

The first revision prints `7`. The interrupted rename must produce `E0583`. The repaired revision must print `11`.

```sh
./target/debug/compiler-lab validate revisions \
  --internal-toolchain nightly-2026-10-19 --out runs/validation-revisions
```

`--internal-toolchain` runs upstream query assertions with an exact dated nightly.
`--daemon ra-jit` and `--daemon rustd` select private persistent servers.
Both protocols need Rust `1.99.0`.
`--daemon-tools` selects the daemon tool directory, with `.tools/bin` by default.
A refused daemon tool directory names its path.
A refused compiletest filter names its path.
A compiletest refusal names its cause in `detail`.
A compiletest report carries its lane outcome and a `detail`.
Keep daemon paths short because Unix socket paths use fixed limits.
Reports retain cache state, executable hashes, readiness, and cache protocol traces.
A stopped case writes its name into `detail`, for example `Case executable-model is incomplete`.
A cache trace refusal ends with one full stop.

`--alternate-toolchain` repeats the sequence with another compiler and the same retained target.
`--restart-daemons` restarts selected daemons halfway through their sequences and preserves private caches.
`--backend` selects code generation.
Persistent daemons need rustc because each daemon selects its own code generation.

#### Observer and invalidation control

Use `--observer-control fixed` or `--observer-control seeded` for the controlled query-engine experiment.
Both modes start from equivalent private source, dependency, compiler, and cache identities.
The sequence includes initial, no-op, nested-body, signature, dependency, insertion, removal, and revert revisions.
Each revision must match its non-incremental native reference.

```sh
./target/debug/compiler-lab validate revisions --toolchain 1.99.0 \
  --observer-control fixed --out runs/observer-fixed

./target/debug/compiler-lab validate revisions --toolchain 1.99.0 \
  --observer-control seeded --out runs/observer-seeded

./target/debug/compiler-lab validate revisions --toolchain 1.99.0 \
  --observer-replay runs/observer-seeded/observer/replay.json \
  --out runs/observer-replay
```

The fixed control passes. The seeded control and its replay return exit code `1`.
A failing revision names its first cause in `detail`, and that detail ends with one full stop.
Their semantic results pass, but their work results reject excess query evaluations.

The controlled engine uses stable lexical function identities.
Its query counters do not measure native compiled functions or native query reuse.
The seed adds body dependencies to unchanged name observations.
It tests the harness, not an upstream Blaze compiler.

The report separates semantic results, work verdicts, collection status, and descriptive timing distributions under `observer`.
Each revision has one native timing sample per mode.
One sample does not establish a timing difference. No timing threshold affects acceptance.
Missing or partial counters, failed builds, and interrupted collection cannot pass the work check.

The `observer/` directory retains replay inputs, raw counters, cache evidence, native results, and cleanup evidence.
Collection errors remove private temporary state.
Replay needs the same compiler, harness executable, engine source, fixture sources, and work expectations.

Native observer controls and work counters remain unavailable for rustc, cg-clif, cg-gcc, RaJit, Rustd, and Blaze.
RaJit and Rustd are not Blaze.
A live upstream experiment needs documented observer controls, trustworthy counters, and a pinned adapter protocol.

### MIR and backend matrix

Enter `nix develop .#validation` before these pinned-nightly commands.

```sh
./target/debug/compiler-lab validate mir \
  --toolchain nightly-2026-10-19 --compare-executables --out runs/validation-mir

./target/debug/compiler-lab validate matrix \
  --backend rustc --backend cg-clif --toolchain nightly-2026-10-19 \
  --out runs/validation-matrix
```

`mir` emits MIR, runs `-Zvalidate-mir`, and repeats validation with `-Zmir-opt-level=4` for each fixture.
An absent `--source` file is an invalid argument, and the lane exits `2`.
The error names its path.
A directory is not a file.
`--dump-mir` retains pass output for one rustc filter.
A failed matrix names the checks that did not pass in `detail`.
Each name carries its outcome, such as `rustc/mir (fail)`.
The matrix keeps the outcome that the child lane wrote.
`--backend` affects executable comparisons only.
MIR emission and validation always use the rustc frontend.
`--compare-executables` executes optimized and unoptimized binaries.
A failed report carries `detail` when the compiler lacks the flag probe.
The detail names the refused flags, such as `-Zvalidate-mir`.
A MIR detail ends with one full stop.
A matrix detail ends with one full stop.
A passing matrix names its check and backend counts.
A missing child report keeps its check error as the cause.

`--debug-toolchain` repeats checks with a linked debug-assertion compiler.
It also needs a build record through `--debug-provenance`.
An input path cannot pass through a symbolic link. The error names the link and the remedy.
An absent record reports `unavailable`. The detail names the path.

`matrix` retains independent check reports and a shared summary in backend-specific directories.
The default backend is rustc.
`--check` selects `revisions`, `mir`, `conformance`, or `corpus`.
The default selects all four.
`--fixture` selects conformance fixtures.
The default selects `aggregates`, `enums`, and `generics`.

Duplicate backend or check selections cause rejection.
cg-gcc needs `--gcc-backend`, `--gcc-sysroot`, and `--gcc-library`.
An absent prerequisite reports `unavailable` inside the check report, with a setup hint.
The summary row then counts as a failure.

### Semantic conformance

Fixtures cover aggregates, enums, generics, trait objects, closures, function pointers, moves, constants, cross-crate generics, and unwinding.
The check compares stdout and exit status at optimization levels 0 and 2.
Without `--fixture`, the command runs all ten fixtures at both levels.

```sh
./target/debug/compiler-lab validate conformance \
  --fixture aggregates --fixture cross-crate-generics --out runs/validation-conformance
```

#### Switch constant evaluation

```sh
./target/debug/compiler-lab validate conformance \
  --mode switch-ctfe --out runs/switch-ctfe
```

This mode uses all 24 fixed switch shapes. It compiles each kernel in a constant expression and calls the same kernel with external inputs.
At O0 and O3, the checker compares each of the 370 constant results and each runtime result with the case model.

`rows.json` records the shape, input pair, and expected word. The process logs retain both output words. A mismatch names the shape, row, and lane.

#### Rust release corpus

The opt-in release corpus covers the Rust 1.100 stable surface.
It needs `--mode builtin` and a compiler at 1.100.0 or newer.

```sh
./target/debug/compiler-lab validate conformance --release \
  --toolchain 1.100.0 --out runs/validation-rust-1-100
```

`--release` selects nine fixtures.
They cover `Result<T, !>`, `Infallible`, editions 2018, 2021, and 2024, a compile-fail `!` case, the never-type fallback pair, the stable `Allocator` trait, and `DropGuard`.
The compile-fail case expects `E0308`.
A local run with rustc 1.100.0 passed 17 conformance tests.
The default pin stays at 1.99.0.
The release corpus stays opt-in.
The fallback case calls a trait method on a diverging inference variable.
It expects `E0599`.
The annotation case fixes the type to `()` and runs.
The allocator fixture checks alignment, zero-sized allocation, a forced grow, a shrink, content preservation, and balanced deallocation.
It uses a refusing allocator to check fallible allocation failure.
It tracks live and peak bytes without an exact allocation count or capacity.
The guard fixture checks normal cleanup, early return, dismissal, and panic unwinding.
It also checks owned capture on scope exit and dismissal without a cleanup call.

Each result binds the edition, the expectation, the diagnostic code, the minimum release, and both compiler releases.
A compiler below 1.100.0 receives `unsupported` for every fixture, and the whole run reports `unsupported`.
The default run still uses the ten original fixtures, so the pinned 1.99.0 toolchain is unchanged.
`--release` cannot combine with `--fixture`, and it cannot run in daemon or compiletest mode.
The corpus runs the host target only.
The session retains the rustc and Cargo digests, the sysroot, and every command.

The repository does not use these APIs.
The only allocator reference is the external spacewasm allocator.
The lane does not move the pinned Rust, MSRV, Verus, Charon, Aeneas, or firmware toolchains.

`--mode daemon` uses a persistent server.
That mode holds no proven O2 or unwind contract. It reports `unsupported` for those rows.
`--mode compiletest` uses the upstream bootstrap harness and upstream expectations.
Prepare a clean Rust checkout with the exact commit and necessary submodules:

```sh
./target/debug/compiler-lab validate conformance \
  --mode compiletest --rust-checkout .tools/rust-validation \
  --rust-revision 6a58677913ae3e443146503de3933abef0b2eda3 \
  --suite-filter tests/ui/consts/tuple-struct-constructors.rs \
  --toolchain nightly-2026-10-19 --max-storage-mib 16384 \
  --timeout-ms 1800000 --out runs/validation-compiletest
```

An absent Rust checkout or suite path is an invalid input, and the error names the path.
A checkout identity command that fails reports `harness_error` and names its own error line.
A revision mismatch names the checkout revision and the pin.
A dirty checkout names its first porcelain line.
`--python`, `--llvm-config`, and `--llvm-filecheck` belong to `--mode compiletest`. Other modes reject them.
Bootstrap can download its pinned CI LLVM archive.
On macOS, bootstrap sets `DYLD_LIBRARY_PATH` to stage0 compiler libraries.
The C compiler must match stage0 LLVM.
The validation shell places the host compiler first for this reason.

### External candidate intake

The opt-in `external` action admits retained candidate bytes against one frozen seed and an editable envelope. It then compiles the admitted candidates through the compile-only trial path.

Run:

```sh
compiler-lab validate source-fuzz \
  --toolchain 1.99.0 --out runs/validation-external \
  external --manifest validation/external_candidates/manifest.json
```

The manifest binds the seed source, the editable regions with their original digests, and each candidate with its source digest and exact edits.
The manifest also declares a budget with the candidate count and the compile count.
A candidate list over the declared count is an invalid argument.
An admitted list over the declared compile budget is an invalid argument.
The intake applies the edits to the frozen bytes and refuses anything that does not rebuild the claimed candidate.
The refusals stay distinct: overlapping edits, edits outside the envelope, a changed preimage, candidate bytes that differ, stale region digests, duplicate identities, a unicode char offset, a deep syntax nesting, oversized and unreadable candidates.
A repeated identity with different bytes refuses every entry for that id, so the manifest order cannot select the survivor.
The candidate record holds only the identity, the bytes, the edits, and the provenance. Any other field is a parse error that names the permitted fields.
Adjacent spans admit, and nested spans refuse with the overlap reason.
Byte offsets admit a multi-byte seed, and char offsets refuse with the changed-preimage reason.
The admitted trials keep `trial.json`, and the replay path reads them.
A trial without a failure contract gets an explicit replay refusal.
The intake bounds the bracket nesting at 512 before any syntax parse, so a deep source cannot overflow the validator.
A stale envelope digest refuses with the differing region range.
A seed over the bound is an invalid argument, and a candidate over the bound refuses with the nesting reason.
An ordinary compile rejection stays distinct from the accepted outcome, and the trial records it as an expected user rejection.
Each control keeps its own outcome.
An accepted input reports `pass` with `accepted`.
An ordinary rejection reports `pass` with `expected_user_rejection`.
An operating-system kill reports `fail` with `compiler_signal` and the signal number.
A slow compile reports `timeout` with no failure contract.
The `compiler_signal` kind also covers an external kill, so its evidence can be empty.
An admitted trial with a failure contract replays through the replay action and repeats the contract.
The reducer accepts a named ICE text or a compiler signal.
It compares the full failure record, so the kind, the termination, and the evidence fingerprint must match.
On the allocation-failure bundle it tries five node removals, accepts the one that keeps the signal, and finishes with a final replay of the same contract.
The producer identity stays untrusted metadata.
Admitted candidates compile through the existing trial path, and the trial retains the process and failure evidence.
The lane stays default off.

### Regression and corpus

`regression` accepts lab, reduction, or source-fuzz bundles.
It repeats recorded compiler arguments and the exact failure predicate.
Use a failure bundle from your own campaign:

```sh
./target/debug/compiler-lab validate regression \
  --bundle runs/validation-source-fuzz/trials/000000 \
  --out runs/validation-regression
```

An absent bundle is an invalid argument, and the error names its path.
The trial must hold a selected failure.
A bundle without a supported failure keeps `unverified` in its `original` record.
A passing trial reports `The source trial has no selected failure` in its `original.error` field.
The report also keeps `classification`, `original`, `standalone`, `latest_nightly`, `bisection`, and `diagnostic_groups`.

`--control` identifies intentional faults or diagnostic-panic controls.
Standalone `--source` needs `--failure-kind` and an exact `--diagnostic` marker.
An absent source file is an invalid argument with exit `2`. The error names its path.
The command writes `failure.json` only after reproduction of the selected predicate.
A malformed `--predicate` file is an invalid argument, and the error names the file.
An absent `--predicate` file is also invalid, and the error names the path.
`--latest-nightly` checks the installed nightly without an update.
`--bisect`, `--bisect-start`, and `--bisect-end` bound an external compiler search.
External output does not confirm a compiler defect.

```sh
./target/debug/compiler-lab validate corpus --out runs/validation-corpus
./target/debug/compiler-lab validate corpus --manifest validation/corpus/manifest.json --out runs/corpus-cfg-if
```

`corpus` compares `cargo check`, `cargo build`, and `cargo test` for pinned projects.
Its report holds `projects`, `setup_outcome`, and `test_scope` next to `error`.
The built-in workspace has two crates and a controlled dependency edit.

The tracked `validation/corpus/manifest.json` pins `cfg-if` 1.0.5, `equivalent` 1.0.3, `colorchoice` 1.0.5, `form_urlencoded` 1.2.2, `stable_deref_trait` 1.2.1, `number_prefix` 0.4.0, `typeid` 1.0.3, `crunchy` 0.2.4, `tree-sitter-language` 0.1.9, and `rustc-hash` 1.1.0 as independent projects.
The snapshot and lock file have BLAKE3 identities.
The crates other than `form_urlencoded` have no runtime or development dependencies.
`form_urlencoded` uses a vendored `percent-encoding` source.
The `number_prefix` snapshot removes absolute exclude paths from its published manifest.
The `typeid` and `crunchy` snapshots exercise build scripts.

The [corpus receipt](../validation/corpus/receipt.json) records the ten-project adoption decision and the build-system blocker.
It also records the Git-source blocker.

The protocol workflow runs the corpus stages through the process lifecycle model.
It runs the corpus at the default and optimized profiles.

`--manifest` selects schema 1 project data with BLAKE3 tree identities.
`--allow-git` allows HTTPS acquisition at exact commits.
An absent, unreadable, or malformed manifest is an invalid input, and the error names its path.
Without it, the command accepts snapshots only.

A project can declare a source-feature profile.
`--ast-grep <exe>` supplies the pinned engine.
`--require-feature <id>` selects only projects that declare every named feature.
The profile names a rule directory, required rule identities, file and match budgets, and one optional structural edit.
The scan records the engine path, version, and BLAKE3 digest.
It records each rule identity, language, and digest.
It records exact file paths, byte ranges, matched text, and replacement bytes.
Matches sort by path, byte range, and rule identity.
A missing engine reports `unavailable`.
A missing required feature reports `unverified` with the rule name.
A file or match budget stop reports `unverified` and sets `truncated`.
A non-Rust grammar reports `unsupported`.
The structural edit needs exactly one match and a changed replacement.
Zero matches, multiple matches, an unchanged replacement, or a changed lock reject the edit.
The edited snapshot keeps the original lock identity and runs the same reference and candidate stages.
The report labels the inventory and the edit as source evidence.
It does not claim execution coverage, a compiler defect, or a specification proof.
The [structural fixture](../validation/corpus_structural/manifest.json) and its [receipt](../validation/corpus_structural/receipt.json) record the pilot.

The command reads and parses the caller manifest once, before it creates the output session.
`input-manifest.json` retains those exact bytes.
Corpus execution uses that captured manifest and its canonical base directory.
Later file changes cannot remove captured dependency revisions.
Symbolic-link aliases keep the resolved manifest directory for relative snapshot paths.
This captures the bytes from that read, not atomic filesystem state.

Workspace admission parses Cargo metadata only when stdout has explicit UTF-8 evidence.
Invalid bytes or unknown encoding report `harness_error` before `check`, `build`, or `test`.
A genuine UTF-8 replacement character remains valid path data.
Command records retain native output and its encoding state.

The lab adds owner write permission to copied sources and preserves executable bits.
Original inputs stay unchanged.
Each stage reports separately.
`check` tests types, `build` builds binaries and tests, and `test` executes tests.
A reference failure can leave a candidate outcome unverified.
Unavailable tools never count as passes.

### Debugger

```sh
./target/debug/compiler-lab validate debugger \
  --debugger /usr/bin/lldb --out runs/validation-debugger
```

LLDB needs the Python SB API and permission to debug child processes.
The fixture needs two resolved breakpoints, expected source locations, three stack frames, and exact local values.
Reports record breakpoint identifiers, hit counts, frames, local types, and values.

Before decoding, the lane checks that `lldb_result.json` is a regular file.
Symbolic links, FIFOs, directories, and sockets report `harness_error` after a successful debugger process.
An absent receipt remains `unsupported`, and malformed regular JSON remains `harness_error`.
Process failures, signals, timeouts, and storage stops retain their process-derived outcomes.
The file-type check prevents a FIFO read after command completion.
This check does not establish an atomic file identity or an OS sandbox.

Each of the three checked frames needs a line inside the frozen fixture source.
The first frame must also match the requested breakpoint line.
The frame check names the permitted source line range.

The `breakpoint-identities` check needs two distinct, nonzero breakpoint IDs.
IDs need not be consecutive.

Denied permission produces `unavailable` with LLDB output.
A refused inspection names the executable that LLDB could not inspect.

Debugger reports and driver records use schema `3`.
Each local retains `type_name`, `byte_size`, and `signed_integer`.
The i64 check needs eight bytes and a signed integer type from the SB API.

The driver records `decoded.executable.path` and `decoded.executable.sha256` from the actual SB target.
The report freezes `fixture.executable_sha256` after compilation and before debugger execution.
Both the canonical path and digest must match before acceptance.
Missing identities, changed paths, and changed bytes cannot pass.

Before acceptance, the retained executable must remain a regular file with the frozen SHA-256 digest.
A missing, changed, or nonregular file reports `harness_error`, even when the decoded receipt names the original digest.
The report retains decoded observations and the frozen fixture digest.
Nonzero exits, signals, timeouts, and storage stops keep their process-derived outcomes.

After successful compilation, the retained source must match `fixture.source_blake3` and its original byte length.
The lane repeats this check before successful inspection acceptance.
Missing, changed, symbolic-link, or nonregular source reports `harness_error`.
Reports retain the frozen source digest and any decoded observations.
Process failures, timeouts, and storage stops retain their own outcomes.
These checks establish stage-boundary file identity, not atomic execution identity.

The report freezes `debugger.blake3` before the version probe.
The lane checks that digest before inspection and before successful acceptance.
The debugger path must still resolve to a regular file with the frozen byte digest.
A missing, changed, or nonregular tool blocks inspection or successful acceptance with `harness_error`.
Symbolic-link tool aliases remain supported.
Actual process failures and resource stops retain their own outcomes.

The report records `driver.path` and freezes `driver.blake3` from the embedded LLDB driver bytes.
Before successful acceptance, that path must remain a regular file with the frozen BLAKE3 digest.
Changed, missing, symbolic-link, FIFO, or directory driver paths report `harness_error`.
The report retains decoded observations and the original driver identity.
Process failures, resource stops, and receipt errors retain their own outcomes.

The report freezes `commands.path` and `commands.blake3` from `lldb_commands.txt` before inspection.
These bytes include the driver import and the encoded source, executable, breakpoint lines, work directory, and result path.
Before successful acceptance, that path must remain a regular file with the frozen BLAKE3 digest.
Changed, missing, symbolic-link, FIFO, or directory command paths report `harness_error`.
The report retains decoded observations and the original command identity.
Process failures, resource stops, and receipt errors retain their own outcomes.

The decoder checks regular-file type on the opened handle before it reads JSON.
Unix opens use `O_NONBLOCK` and `O_NOFOLLOW`.
These flags refuse substituted FIFOs without a writer and prevent final symbolic-link traversal.
After a successful inspection, missing observations report `unsupported` and malformed JSON reports `harness_error`.
Process failures and resource stops retain their own outcomes.
These checks do not establish atomic content or execution identity.



Schema `3` replaces the fixture's `executable_blake3` field with `executable_sha256`.
Other decoder schemas cannot pass.
The digest describes file bytes, not resident process memory.

Display names remain descriptive, because LLDB can name a Rust `i64` as `long`.
Type metadata, exact values, and readable variables must all match.
Records without type metadata cannot pass.

An absent debugger, nonzero version exit, or version signal stop produces `unavailable`.
A version probe that reaches its deadline reports `timeout`.
A storage stop reports `storage_limit`.
A failed debugger command names its process status, exit state, and first stderr line.

Reports retain decoded observations after a nonzero inspection exit, a signal, or a timeout.
Partial observations cannot satisfy the complete debugger check.
An invalid record adds a diagnostic but does not replace a process failure.
Retained facts do not override a process stop.

The target check compares the selected compiler target with the parsed LLDB target.
It checks architecture, vendor, operating system, ABI environment, and binary format.
Reports retain both original target strings.

The comparison treats `arm64` and `aarch64` as the same architecture.
A Rust `darwin` target without a version accepts LLDB `darwin` or `macosx` versions.
For Linux only, `pc` and `unknown` vendor spellings are equivalent.
Malformed triples, unknown architectures or operating systems, and target mismatches cannot pass.

`--replay <dir>` revalidates a retained debugger bundle without a debugger process.
It reads the retained report, fixture source, executable, driver, commands, and decoded record.
It checks their recorded digests and re-runs the normalized checks.
A changed source, executable, tool, driver, command file, or decoded record reports `harness_error`.
The replay keeps the original outcome, so an unavailable inspection stays `unavailable`.
This replay does not supply live debugger, GDB, rr, or isolation qualification.

#### Optimized debugger locations

Use `--optimized` to check the same fixture at O2. Without this option, the O0 frame and local checks do not change.

```sh
./target/debug/compiler-lab validate debugger --optimized --out runs/debugger-o2
```

On Darwin, use a linker, SDK, and `dsymutil` from a compatible tool set.
The [arm64 receipt](../validation/optimized_debugger_locations/receipt.json) uses Apple Command Line Tools for `CC`, `LINKER`, `SDKROOT`, and `DEVELOPER_DIR`.
A zero compiler exit without the packed DWARF file does not supply O2 debug evidence.

The O2 report retains the module identity, debug file digest, requested markers, resolved addresses, and inline call sites.
Each live stop needs the requested breakpoint and location ID, a new stop ID, and one matching fixture frame.
An inline call site identifies the caller frame, not the local scope of the inline function.
Only a confirmed frame can supply `scalar`, the two `pair` fields, or `seed`. The fixture caller supplies `outer_seed`.

`checks[].status` distinguishes an unresolved source marker, an unavailable local, an incorrect type, and an incorrect readable value.
After both stops pass, the checker compares the same second scalar with the stale first value of `-37` instead of `-32`.
The control must reject that value in the same frame. Replay also checks the retained debug file digest.

| Rust 1.99.0 build | Static locations for fixture lines 11 and 14 | Live stops |
| --- | --- | ---: |
| O0 | `debugger_fixture.rs:11` and `debugger_fixture.rs:14` | 0 |
| O2 | Two addresses at `hint.rs:491`, with inline call sites at fixture lines 11 and 14 | 0 |

LLDB reported a launch permission error for both builds. Neither result supplies live local values.

### Source mutations

```sh
./target/debug/compiler-lab validate source-fuzz \
  --out runs/validation-source-fuzz campaign --trials 100 --seed 1
```

The campaign compiles syntax-aware mutations.
Programs never execute and imported source never enters the native JIT.
`--manifest` selects a schema 1 corpus.
Dependencies must be prebuilt rlibs.
The harness does not run Cargo or build scripts.

The harness retains each dependency as `dependencies/lib<name>.rlib`.
The logical name stays unchanged in `--extern`.
This form supports ordinary names, aliases, and names with a `lib` prefix.
Replay and reduction reuse each saved dependency path and digest.

The static source screen rejects visible `include!`, `include_str!`, and `include_bytes!` calls, including nested calls and raw identifier spellings.
It inspects tokens instead of rendered text.
String literals and identifier comparisons do not create external input claims.
This check does not expand arbitrary macros.

`--max-source-bytes` defaults to 262,144 and accepts `1` or more.
`--trials` defaults to 100 and `--seed` defaults to 1.
`--structural-operators` adds shift and comparison edits to the default `syn` family.
The default family stays unchanged.
The flag records the exact operator edit in each trial.
The [structural control](../validation/source_fuzz/structural/run/report.json) compiles four trials with shift and comparison edits.
This is a bounded `syn` pilot. It is not the ast-grep adapter from #108.
`--ast-grep <exe> --ast-grep-rules <dir>` selects the live structural provider.
The provider scans each eligible seed and applies one replacement per trial.
It records the rule, range, replacement, and captures.
The `syn` provider stays the default, and the two providers are exclusive.
The [live control](../validation/source_fuzz/ast_grep_live/run/report.json) uses a local fake that returns one shift edit.
It proves the provider path, not a real ast-grep match.
The saved receipt pilot above uses the real ast-grep proposals.
The [real mutation pilot](../validation/source_fuzz/ast_grep_real/receipt.json) scans two seeds with the six tracked rules.
It compares eight ast-grep trials with eight `syn` trials at one sampling seed.
Both providers admit both seeds and compile every trial.
The ast-grep provider applies one rule edit per trial.
The `syn` provider applies one to four expression edits per trial.
A second run with the same seed produced the same mutation records.
The pilot is compile-only and reports no defect.
A campaign needs at least one trial, and a zero count is an invalid argument.
Internal-feature seeds need `--include-internal`.
Each failure has an explicit contract, such as an ICE marker or assertion.
`--reduce-steps` bounds proposal attempts for same-ICE reduction and defaults to zero.

`--ast-grep <exe> --ast-grep-reduce <dir>` adds expression proposals to reduction.
The option needs `--reduce-steps` greater than zero.
The [reduction rules](../validation/source_fuzz/reduction_rules) replace a compound expression with a captured operand or apply a literal identity.
Reduction tries item and statement deletion first.
It then tries expression proposals in rule-id, byte-range, and replacement order.
An accepted proposal restarts both lists against its new source.
Every proposal must parse as Rust and must make the source strictly smaller.
The scan keeps at most 256 expression proposals for one source.
Identical candidate bytes are compiled at most once.
`reduction.json` records proposed, skipped, attempted, and accepted counts, the termination reason, and each compiled step.
A step records its kind, rule identity, exact proposal, before and after digests, byte counts, outcome, and acceptance.
The final replay stays unchanged.
An ast-grep scan failure reports `unverified` and keeps every verified child.
The deletion reducer still runs without ast-grep or expression rules.
The counts describe the configured rule set and budget, not global minimality.

A campaign writes each trial under `trials/<six-digit index>`.
A passing trial holds no selected failure.
Campaign reports, replay reports, and trial records use schema `2`.
Corpus manifests retain schema `1`.

A campaign also names an absent source corpus manifest in its error.
A directory manifest is invalid, and the error says it is not a file at that path.
`source-fuzz replay --bundle` compiles an exact trial artifact under its original contract.
A trial without a saved failure contract refuses and names its record.
An absent bundle is an invalid argument, and the error names its path.
Replay rejects symbolic links and names the link and its remedy.
Place common options, including `--out`, before `campaign` or `replay`.
Replay rejects changed source, failure kinds, or markers.
It needs the same compiler, arguments, environment, and dependency content.

After each completed compiler command, retained `source.rs` must remain a regular file with its original byte count and BLAKE3 digest.
A changed, missing, symbolic-link, or nonregular source reports `harness_error`.
The report retains the actual process record and does not select a compiler failure.
Trials use `compilation: source_identity_error` and optional `detail` for the cause.
Screen errors prevent eligibility, and reduction errors preserve the last verified child.
Campaign, replay, and reduction reports retain the source cause.
A replay pass names its matched observations.

Each declared dependency must also remain a regular file with its frozen BLAKE3 digest.
Dependency paths must not contain symbolic links.
A failed dependency check reports `harness_error` without a selected compiler failure.
Trials use `compilation: dependency_identity_error`, preserve the process record, and name the cause.

Each compiler pipe has a one MiB capture bound.
A complete capture exactly at that bound remains eligible.
Oversized stdout or stderr reports `unverified` without a selected compiler failure.
Trials name `compilation: output_incomplete` and retain the original process record.

Incomplete reference screens cannot supply mutation trials.
Saved trials with incomplete output cannot satisfy replay or regression export.
Reduction stops on incomplete output and retains its original and last verified child.

Timeout and storage stops keep their resource outcomes.
These checks bind file bytes at compiler boundaries, not an atomic execution identity.

The failure identity binds its kind, observed termination, and conservatively normalized diagnostics.

The normalizer ignores outer formatting whitespace.
It normalizes source position numbers only in rustc panic headers.
Compiler paths in those headers remain exact.

It preserves internal spaces, tabs, and Unicode whitespace in retained diagnostic values and query identities.
ICE messages, panic messages, and signal diagnostics keep text that resembles a source location.
Diagnostic values such as `value.rs:11:2` remain exact.

Panic and ICE messages retain every message line, including assertion values, internal blank lines, and indentation.
Capture stops at a backtrace, a backtrace request note, a query stack, another compiler diagnostic, or the end of stderr.
Query identities remain separate evidence.
Each message uses one evidence field, so message text cannot become query evidence.

A Unix signal identity includes its number, host operating system, and architecture.
Exact replay needs the current operating system and architecture.
Distinct signals cannot satisfy one failure contract, even with identical or empty diagnostics.
The process retains `core_dumped`, but failure equivalence excludes this host-policy flag.
That flag does not establish that a core artifact exists.

Schema-1 trials remain readable, but replay and regression export report `unsupported` before compilation.
Missing or unknown termination cannot establish an exact failure.
Malformed termination records and inconsistent saved failure evidence refuse replay.

Schema-2 saved failures must agree with their raw process evidence under this rule.
Old identities that discarded diagnostic content or meaningful whitespace refuse replay and regression export.

Controller timeouts and storage stops retain their resource outcomes and do not become compiler failures.
Reduction still needs a named ICE and preserves its exact termination and diagnostic identity.

After the proposal search, reduction adds one fresh, bounded verification of its best accepted source.
`final_trial` identifies the best accepted trial, and `final_replay` identifies its independent verification trial.
Final verification reuses the original compiler, backend, flags, environment, edition, crate type, and dependency contents.
Only the same complete named ICE failure can pass.
A mismatch remains explicit, and the original and best accepted artifacts remain intact.

An interrupted proposal search keeps its timeout or storage-limit outcome and does not start final verification.
`final_replay` is null when verification does not start.
Replay and campaign reports retain the reduction outcome and name its cause.
Final verification uses at most one extra compiler call beyond the proposal budget.
A completed search does not establish global minimality.

Compile limits do not create an OS sandbox.

### VeriISLE rule checks

The opt-in runner checks a pinned Cranelift rule cohort with the ISLE verifier:

```sh
python3 validation/veriisle/run.py --wasmtime .tools/veriisle/wasmtime
```

The runner needs the wasmtime `v50.0.0` checkout, the `cranelift-isle-veri` build, and `z3` plus `cvc5` on `PATH`.
It runs three bounded checks and writes `validation/veriisle/receipt.json`.

| Check | Config | Applicable | Passed | Refuted | Unknown |
| --- | --- | --- | --- | --- | --- |
| Integer simplify smoke | `opt-fast.args` | 5801 | 5785 | 0 | 16 |
| Wrong rewrite control | `opt-fast.args` | 5801 | 5781 | 4 | 16 |
| AArch64 add family | `aarch64-fast.args` | 532 | 528 | 0 | 4 |

The wrong-rewrite check patches the `iadd_x_plus_zero` rule to negate its operand, runs, restores the file, and must report refutations.
The check runs with `--print-counterexample`, and the runner reads each model back.
Each retained model names an 8-bit `iadd` input and the result of the original rule.
The runner recomputes the sum and the mutated side, and the receipt records four consistent witnesses.
A model whose sum or mutated side disagrees with the retained line fails the run.
The runner fails when the smoke check refutes anything, when the control refutes nothing, or when the AArch64 add check refutes anything.

The receipt pins the wasmtime tag and revision, the solver versions, and the summary of each check.
It also holds the SHA-256 digest of every ISLE rule file, every verifier config, and the ASL and ISA-spec sources, so a changed input invalidates the receipt.
The default exclusions skip vector, atomic, spectre, narrow-float, address-mode constant, and i128 tags, so the coverage is the selected cohort and not the complete compiler.
Unknown results stay distinct from passes.
The solvers, the specifications, and the ISLE tool are trusted components, and a pass is an SMT result for the checked expansions only.
The checked cohort is the mid-end simplify rules and one AArch64 add family, and the lab consumes Cranelift 0.137.0 through its pinned codegen dependency. The lane does not claim that every generated function exercises every checked rule.
Reusing a query cache is not a fresh solver result.

### External pilot measurement

The pilot freezes 16 seeds under `validation/external_pilot/seeds/` and runs the available arms at a declared budget.

| Arm | Sampling seed | Candidates | Admitted | Accepted | User rejection | Failure |
| --- | --- | --- | --- | --- | --- | --- |
| Built-in `syn` mutation | 1 | 128 | 128 | 118 | 10 | 0 |
| Built-in `syn` mutation | 2 | 128 | 128 | 116 | 12 | 0 |
| Built-in `syn` mutation | 3 | 128 | 128 | 115 | 13 | 0 |
| ast-grep 0.44.0 | none | 16 | 16 | 16 | 0 | 0 |
| Built-in, final half | 1 | 64 | 64 | 58 | 6 | 0 |
| Built-in, final half | 2 | 64 | 64 | 57 | 7 | 0 |
| Built-in, final half | 3 | 64 | 64 | 61 | 3 | 0 |
| ast-grep, final half | none | 4 | 4 | 4 | 0 | 0 |

The built-in arm runs eight mutation trials per seed at three sampling seeds.
The ast-grep arm is deterministic, so its one run covers every sampling seed.
The ast-grep arm enumerates its six rules over the same seeds with a candidate budget of 128.
The rules match one site per seed, so the vocabulary exhausts at 16 candidates.
The run records the exhaustion and does not pad the list with duplicates.
The causal and masked diffusion arms are unavailable, and the summary names them so.

The pilot publishes a null result. Neither available arm recorded a compiler failure, so no defect claim follows.
The development half and the final half split in `partition.json`, and the split was committed before the final run.
The final half repeats the null result at every sampling seed.
The measurement file is `validation/external_pilot/measurement.json`, and the arm receipts sit beside it.

### External candidates from ast-grep

The adapter receipt converts to external manifests:

```sh
nix shell nixpkgs#b3sum nixpkgs#python3 -c sh -c \
  'python3 validation/ast_grep/to_external_manifest.py \
     --out validation/source_fuzz/ast_grep'
```

The converter needs `b3sum` on `PATH`.
The converter groups the retained proposals by corpus file.
It freezes the file bytes as the seed, maps each proposal range to one envelope region, and writes one candidate per proposal.
It rebuilds every candidate byte string and refuses a digest mismatch against the receipt.
The pilot wrote the manifests under `validation/source_fuzz/ast_grep/`.

The pilot run admits 9 proposals across three files, and all 9 compile to `pass`.
The [comparison](../validation/source_fuzz/ast_grep/run-comparisons/report.json), [shift](../validation/source_fuzz/ast_grep/run-shifts/report.json), and [unicode](../validation/source_fuzz/ast_grep/run-unicode/report.json) reports retain the three external runs.
These runs consume the saved receipt, not a live ast-grep scan.
The synonym and shift rules produce type-correct programs, so this arm measures admission and typecheck rates, not defect discovery.
A missing optional provider is reported unavailable and is not replaced.

### ast-grep structural proposals

```sh
nix shell nixpkgs#ast-grep nixpkgs#python3 -c sh -c \
  'python3 validation/ast_grep/run.py \
     --ast-grep "$(command -v ast-grep)" \
     --out validation/ast_grep/receipt.json'
```

The opt-in adapter enumerates structural matches and edit proposals with ast-grep.
It keeps the existing `syn` mutation provider unchanged.
The caller owns syntax admission, compilation, and oracle decisions.
The adapter makes no semantic-equivalence claim.

The [receipt](../validation/ast_grep/receipt.json) pins ast-grep 0.51.3
and its binary digest.
The six rules cover both shift directions and four comparison changes.
Each rule has a positive fixture, a negative fixture, and an expected rewrite.
The negative fixtures include generics, strings, and comments.
The corpus holds four small Rust files, a Unicode comment, and a nested shift.

The adapter sorts matches by file, byte range, and rule identity.
It validates every replacement range against the source bytes.
It records overlaps, removes byte-identical candidates, and applies one edit per candidate.
The retained corpus yields 9 candidates, and the run selects all 9.

The run also records ten controls.
A malformed JSON stream reports `incomplete`.
A nonzero tool exit reports `tool-failure`.
A slow scan reports `timeout`.
A nested shift records overlapping candidates.
A budget of one records an exhausted selection.
Replay accepts the unchanged corpus.
A changed corpus file reports `stale-source`.
An expanded replacement range changes only that span.
An absent tool reports a refusal.
A scan with exit status 1 and valid JSON keeps its findings.

`--replay <receipt>` rechecks the retained source and candidate hashes.
It does not call ast-grep.
`--expect <receipt>` compares the tool, rules, and corpus identities before enumeration.
The corpus is small and is not a coverage measurement.
The default lanes stay unchanged.

### rust-analyzer semantic proposals

The opt-in pilot opens the pinned crate in rust-analyzer and requests references and a rename.
It binds each request to the opened document version and the retained source hashes.

```sh
nix shell nixpkgs#rust-analyzer -c sh -c \
  'python3 validation/rust_analyzer/run.py \
     --rust-analyzer "$(command -v rust-analyzer)" \
     --out validation/rust_analyzer'
```

The crate has two functions, and `target` has two references.
The rename to `renamed` returns two edits.
The rename to `caller` returns edits that create a duplicate name, and the pilot rejects them.
A changed file on disk makes the opened snapshot stale, and the pilot rejects it.
An unresolved import returns no references and one `unresolved import` diagnostic.
The build-script crate returns an explicit incomplete outcome. This profile does not evaluate the build script.
A proc-macro workspace expands a generated function. The pilot finds its references and definitions.
The [receipt](../validation/rust_analyzer/receipt.json) records the tool, sources, locations, edits, controls, and replay.

The crate is one ASCII file.
A controlled server cancels an in-flight request and returns `RequestCancelled`.
The client records the cancellation.
A fabricated overlapping edit is rejected.
A truncated hover response is recorded as incomplete.
A controlled server returns two responses in reverse order. The client matches them by id and keeps the canonical proposals.
The cancellation, reorder, and truncation controls use controlled servers.
The collision check is textual, not a full admission policy.
The default lanes stay unchanged.

### ABI Cafe C ABI profile

The opt-in ABI Cafe lane compares separately compiled Rust and C callers and callees on the host C ABI.
The lane is default off.

The [manifest](../validation/abi_cafe/profile.json) freezes the target, convention, representation, toolchains, pairs, generator, writer, and functions before execution.
The [interface](../validation/abi_cafe/tests/profile.kdl) declares one `repr(C)` record with an aggregate return and a nine-argument function.
The `nine_args` function crosses the integer register boundary on this target.
The `make_triple` function returns a 24-byte record and uses the indirect return path.

Install the pinned tool:

```sh
python3 nix/setup-abi-cafe.py
```

Run both directions:

```sh
python3 validation/abi_cafe/run.py \
  --abi-cafe .tools/abi-cafe/bin/abi-cafe \
  --out validation/abi_cafe/receipt.json
```

The runner checks the host triple against the manifest.
Both `cc_calls_rustc` and `rustc_calls_cc` must reach the check phase. Each direction needs one explicit result for each of the four declared functions.
The [receipt](../validation/abi_cafe/receipt.json) records the tool and compiler identities, the manifest and interface hashes, the command, the per-pairing results, and the retained artifacts.
The generated sources, caller and callee objects, static libraries, wrappers, and executables stay under `runs/abi-cafe/`.
The work directory is ignored by Git.

ABI Cafe supplies separate lists of qualified function names and results. The checker matches them by position after it checks their lengths.
Each name must identify the declared interface, options, call direction, and function. An absent result, extra row, or duplicate name cannot establish agreement.

`verdict.pairs` records the result for each function by direction. The checker derives the summary from those results and compares it with the upstream flags and counts.
`incomplete` means that evidence is missing or ambiguous. `value-error` names the function that failed a comparison, even if the upstream summary claims success.

The report controls remove one result, remove both result lists, duplicate a name, and change a summary count. Each change prevents a pass.
They also check a labeled value error, a build without a check, a missing direction, and a different convention.
`report_controls` records each refusal. `run.report` and `run.report_sha256` identify the raw ABI Cafe output.

The value control builds a C caller and a Rust callee with the same `repr(C)` signature.
The callee returns one more than the expected sum.
The caller observes 34 and expects 33, and the runner requires the mismatch.
The [sources](../validation/abi_cafe/negative/caller.c) and [callee](../validation/abi_cafe/negative/callee.rs) are the minimized failing pair.
The [receipt](../validation/abi_cafe/receipt.json) retains the sources, objects, archive, binary, commands, and observation.
Rebuild the pair without ABI Cafe:

```sh
python3 validation/abi_cafe/run.py --replay
```

The profile covers initialized integer arguments and `repr(C)` records on one host target.
The value control is a hand-written wrong-result pair, not a discovered ABI disagreement.
The negative control checks the lane's admission, not a new ABI disagreement.
The linker options are the ABI Cafe invocation.
A failed pairing is an interoperability finding pending attribution.
The lane does not add an ABI to the default `run` or `all` commands.

#### Four- and five-field floating-point records

The separate [floating-point profile](../validation/abi_cafe/float_records/profile.json) tests records on both sides of the Arm four-member limit for homogeneous floating-point aggregates.
The [interface](../validation/abi_cafe/float_records/tests/float_records.kdl) declares `carry4(Float4) -> Float4` and `carry5(Float5) -> Float5`.
Each field uses `float` in C and `f32` in Rust. The test does not use floating-point arithmetic.

Use the same ABI Cafe installation on native `aarch64-apple-darwin` with `rustc` and a Clang-compatible `cc`:

```sh
python3 validation/abi_cafe/float_records/run.py
```

The runner checks both compiler targets before it runs ABI Cafe. A different target gives `unsupported`, not a pass.
It compiles size, alignment, type, and offset assertions against the generated caller and callee definitions in both languages.
`Float4` occupies 16 bytes and `Float5` occupies 20 bytes. Both use four-byte alignment.

Each call direction needs a result for both functions. For each argument and return field, the runner compares both callback observations with the manifest's binary32 word.
The [receipt](../validation/abi_cafe/float_records/receipt.json) records the tools, layouts, per-direction results, field words, and controls.
New runs write `runs/abi-cafe-float/receipt.json`. Use its `work` field to find the generated sources, archives, binaries, and command logs.

The [alternate C callee](../validation/abi_cafe/float_records/swap.c) keeps the `carry5` signature and swaps return fields `a` and `b`.
The control accepts only those two differences at the Rust caller after a successful build, link, and execution.
A missing `carry5` result is incomplete. A rejected C build supplies no field observations.
A pass shows that these compilers exchanged the recorded values. It does not identify the physical registers or establish arithmetic accuracy.

### Wasm fuzz and shrink

The opt-in lane generates integer modules with wasm-tools and executes them with Wasmtime's Cranelift and Winch backends. The lane is default off.

Run:

```sh
python3 nix/setup-wasm-fuzz.py
python3 validation/wasm_fuzz/run.py \
  --wasm-tools .tools/wasm-fuzz/bin/wasm-tools \
  --wasmtime .tools/wasm-fuzz/bin/wasmtime \
  --wasmi .tools/wasm-fuzz/bin/wasmi \
  --out validation/wasm_fuzz/receipt.json
```

The setup script fetches the pinned release archives and checks each binary digest.
The receipt records the versions the pinned binaries report.

Both corpora use the same export contract and disable GC, reference types, SIMD, threads, exceptions, tail calls, memory64, and bulk memory.
For each module, the lane compares `f(3, 5)`, `f(0, 0)`, and `g(7)` separately on three engines.
An integer result needs a successful exit and one word of the declared width. A matching `unreachable` trap counts as a trap, never as a word.

| Corpus | Generator input per seed | Distinct modules from 12 seeds | Matched words | Matched traps | Inconclusive fuel stops |
| --- | --- | ---: | ---: | ---: | ---: |
| Legacy | UTF-8 seed | 5 | 0 | 36 | 0 |
| Numeric | 512 bytes from SHAKE256, `--disallow-traps true` | 12 | 21 | 0 | 15 |

Each call has a 10,000-unit fuel limit. Fuel exhaustion does not establish agreement. The numeric corpus needs integer results for all three calls.
The branch fixture returns `3`, `0`, and `7`. A separate loop exhausts its 1,000-unit budget on all three engines.

The reducer links `f` through an `(i32, i32) -> i32` import. It adds one to the Winch word only after both backends return equal integers.
This labeled adapter fault does not show a compiler defect.

Replay checks both retained binaries, their digests, the engine identities, and the actual observations.
The v1 predicate accepted traps without integer results. Use a v2 receipt for numeric evidence.

```sh
python3 validation/wasm_fuzz/run.py --replay validation/wasm_fuzz/receipt.json \
  --wasmtime .tools/wasm-fuzz/bin/wasmtime --wasmi .tools/wasm-fuzz/bin/wasmi \
  --out runs/wasm-fuzz/replay.json
```

The malformed, invalid, unsupported, and missing-engine controls are rejected.
The malformed control is a missing file.
The invalid control is a module with a broken binary header.
The unsupported control is a valid SIMD module outside the lane profile.
The four classes stay distinct in the receipt.

The [receipt](../validation/wasm_fuzz/receipt.json) records each call and the reduced module bytes. The [replay](../validation/wasm_fuzz/receipt-replay.json) records the rerun.
Cranelift and Winch share Wasmtime. wasmi is the independent interpreter.
The lane stays default off.

### Wasm binary32 addition

This opt-in check compares one runtime `f32.add` with [Berkeley SoftFloat 3e](https://www.jhauser.us/arithmetic/SoftFloat.html).
The [Wasm export](../validation/wasm_f32_add/add.wat) receives two `i32` operands and returns the result bits as `i32`.
The oracle calls `f32_add` on the same words with round-to-nearest, ties-to-even. Neither side reads a decimal floating-point value.

```sh
python3 nix/setup-wasm-fuzz.py
python3 validation/wasm_f32_add/oracle.py
python3 validation/wasm_f32_add/run.py --out runs/wasm-f32-add/receipt.json
python3 validation/wasm_f32_add/run.py --replay runs/wasm-f32-add/receipt.json \
  --out runs/wasm-f32-add/replay.json
```

The oracle setup checks the release archive digest before it builds the executable. Use `--archive` to supply a local `SoftFloat-3e.zip`.
The build needs a little-endian host and a GCC-compatible C compiler. The Wasm setup pins the macOS arm64 binaries.
Use `--wasm-tools`, `--wasmtime`, and `--wasmi` to select local binaries. Use `--engine` to select a subset of the engines.

The [corpus](../validation/wasm_f32_add/vectors.json) covers both halfway ties, negative zero, subnormals, and finite overflow.
The [receipt](../validation/wasm_f32_add/receipt.json) records nine exact matches on each of Cranelift, Winch, and wasmi.
The runner excludes two NaN operand pairs and one pair of opposite infinities before execution. It does not compare exception flags or NaN payloads.

The two labeled controls change a subnormal result and the sign of zero. The bit comparison rejects both changes.
Replay needs the same module, operand words, oracle build, and engine identities. A missing tool cannot supply a match.

### P4 to Rust pilot

The opt-in lane compiles one authored P4 fixture with the pinned x4c and checks the emitted Rust against an authored oracle. The lane is default off.

Run:

```sh
python3 nix/setup-x4c.py
python3 validation/p4_x4c/run.py --out validation/p4_x4c/receipt.json
```

The checkout pins oxidecomputer/p4 at `89b725ca3d534089675ef59f1606882218b6a3c8` and builds with its Rust 1.92.0 toolchain.
The fixture covers one exact-match table with const entries, a broadcast action, an above-width shift, an overflow add, a slice assignment, and one default drop.
The oracle expects the egress port as the shift amount and the wrap to zero.
The broadcast output covers every egress port except the ingress port.
The slice assignment keeps the low nibble of the shifted field.
The packet ether type decodes in network order.
The forwarded packet preserves the bytes after the parsed headers.
A truncated packet panics inside the p4rs runtime. The lane records the panic as its own class.
An unknown action id panics the generated pipeline. An unknown table id is ignored with a warning.
The oracle drives table add, remove, and clear, and observes each state change.
The management mode mirrors the SoftNPU table-state examples with the qualified table ids.
A shift-mutant fixture compiles and its outputs are rejected by the same oracle.
The receipt keeps the compile, oracle, panic, and mutant outcomes distinct.

The [receipt](../validation/p4_x4c/receipt.json) records the compiler identity, the fixture digest, and the outcomes.
The lane claims the fixture subset only. The lane stays default off.

### Rustlantis custom-MIR seeds

The opt-in lane runs a pinned Rustlantis seed batch against six backends.

```sh
python3 validation/rustlantis/run.py
```

The checkout is `cbeuw/rustlantis`, built on `nightly-2026-10-26` after three local patches:

- the removed `box_patterns` feature is dropped,
- the config names the pinned toolchain and removes the abandoned backend entries,
- the difftest environment keeps `RUSTUP_HOME`, `MIRI_SYSROOT`, and `HOME`.

The backends are Miri (three flag sets), LLVM (two optimization levels), and Cranelift.

| Outcome | Seeds 1 to 40 |
| --- | --- |
| Disagreement | 11 |
| Unsupported | 26 |
| Pass | 3 |

The disagreements are Miri tree-borrows reports of undefined behavior while the other backends agree on one hash.
The unsupported seeds hit `core::intrinsics::fmaf64`, which this nightly no longer provides.
The passing seeds are 25, 32, and 34.

The corpus keeps every seed, its source digest, its per-backend class, the agreement hash where present, and the observed feature markers.
Across the 40 seeds, scalar, aggregate, pointer, and call forms appear in every program, and a `match` control-flow form appears in 39.
An earlier marker set looked for `Array(` and `SwitchInt(`, which the generated source does not use. The corrected markers read the `= [` aggregate writes and the `match _` switch form.

Each record pins the generated source digest, so the repro regenerates from its seed.
`--replay <receipt>` regenerates every recorded disagreement, checks the digest, and needs the same outcome. Both seeds reproduced.
The classifier has five unit controls: a two-group log is a disagreement, a one-group compile failure is unsupported, an empty log is a harness error, a clean exit is a pass, and a timeout text stays a disagreement because the outputs split.

The lane also runs the checkout's own deliberate fixtures through `cargo test -p difftest`.
`correct_mir` requires one output across the backends, `invalid_mir` requires one uniform rejection with no UB, and `ub` requires the UB report.
All three pass, and the receipt keeps their names beside the seed batch.
The lane claims a disagreement record only.
Agreement is not a compiler-defect claim, tree borrows stays experimental, and an unsupported intrinsic is not a program defect.
The retained source for each seed sits under `/tmp/rustlantis-<seed>.rs`.

Two reducers run on a recorded disagreement.
The whole-function pass deletes one generated function at a time and keeps a deletion only when the program compiles and the same disagreement remains.
Every generated function is reachable from `main`, so it removed nothing on both seeds.
The statement pass removes one semicolon-terminated line at a time under the same rule.
On seed 1 it removed 40 statements, the attempt cap, and the disagreement persisted while the size fell from 290636 to 289610 bytes.
Each attempt runs the full six-backend comparison, so the cap bounds the cost at about 37 seconds per removal.
The bisection fixture runs one source under two toolchains.
The pinned nightly reports two groups: Miri tree-borrows against the five agreeing backends.
The stable 1.99.0 toolchain rejects the nightly feature and the `-Z` flag, and both backends fail identically.
The classifier reports one group as unsupported, so a syntax rejection is never treated as the target miscompilation.
The receipt is `validation/rustlantis/bisect-1.json`.
The deliberate observation-difference fixture is the checkout's `ub.rs` under the full backend set.
It yields five output groups, and the receipt marks it `intentional: true`.
The fixture is upstream and authored to be undefined, so the split is the deliberate difference and not a compiler-defect finding.

### MIR extraction

The opt-in lane extracts a portable record of local MIR facts with `rustc_public`.

```sh
python3 validation/smir_extract/run.py
```

The extractor runs on `nightly-2026-10-26` with `rustc-dev` and `rustc_public`, built with `-L <toolchain>/lib/rustlib/aarch64-apple-darwin/lib` and run with `DYLD_LIBRARY_PATH` for the driver library.
It lives in the lane, outside the main crate.

The record keeps item names, block and local counts, statement counts, terminator kinds, call target names, and spans.
The MIR phase is recorded as `optimized`: `rustc_public` exposes the post-pass body at this pin, and the extractor never substitutes it for a pre-optimization representation.
The record also holds monomorphized instances beside the definition-level items: each kept instance names its definition, block count, and local count.
The `wrap::<u32>` instance is required, so a generic static call resolves to a real body.
It also keeps the compiler flags and the external crate names, so a feature or dependency change is visible in the identity.

The borrow, move, and drop extractor hooks the `mir_borrowck` query through `override_queries` and collects each body before the optimized body is consumed.
The `caller` body exposes three mutable borrows: `(*_1)`, `(*_5)`, and `_2`.
The pure and callee bodies show no borrow because the mutable reference arrives as a parameter.
The extractor also exports `MoveData` move-outs with their places and locations, and counts `Drop` terminators per body.
The `consume` body owns a `String` and shows two drop terminators.
It exports each assigned place and each direct call target.
The `write_through` body writes `(*_1)`, and `checked_set` writes `((*_1).0: u64)`.
The [receipt](../validation/smir_extract/borrowck-receipt.json) records the borrows, moves, drops, writes, calls, and may-write summaries.
The `caller` summary includes `((*_1).0: u64)` from `checked_set` and `(*_1)` from `write_through`, so the helper writes are visible interprocedurally.
The summaries join direct callees over the local bodies; they are compiler facts, not #194 proof premises.
Numeric compiler ids never leave the process.
The fixture covers a cross-module call (`inner::helper`), a generic `wrap` instance, a struct, a branch, and a tuple return.

The runner extracts twice and requires identical records.
The inventory check requires `inner::helper`, `combine`, `wrap`, and `run`, and the call edges from `run` to `inner::helper` and `combine`.
A corrupted record that renames `combine` is refused.
An opaque `extern "C"` callee appears in `run`'s call targets without a local definition, which keeps the unresolved target visible.
`--expect <receipt>` also refuses a changed flag list, dependency list, or MIR phase.
A record over the 4 MiB limit or a truncated record is refused, and a half-cut copy of the valid record is used as the control.

The record is definition-level only.
Generic instances, optimized bodies, and external bodies are not covered.
The Charon comparison runs on the same fixture with the pinned Charon 0.1.304.
Four functions overlap: `combine`, `inner::helper`, `run`, and `wrap`.
Charon also lists two intrinsic wrappers and two clone entries, and the extractor names the clone impl with its qualified form.
The overlap is regression evidence only.
Neither extractor is claimed to be correct, and the facts beyond the shared function names are not compared.


The receipt pins the compiler version, the target, and the extractor digest.
\`--expect <receipt>\` refuses a record whose compiler or extractor differs, with outcome \`stale-identity\`.

### Recent-results belt component

The opt-in lane checks a bounded belt component: completed results enter at the front, any live position is readable, and old entries displace.

```sh
The `validation/fpga_fixtures/receipt.json` records three pinned open-toolchain FPGA fixtures. The softfpga example synthesizes with Yosys 0.62. The pci_eerie flows stay blocked on Vivado and nextpnr-xilinx. The usb3_pipe suite passes 50 tests before the timeout. The lane stays default off.

python3 validation/rtl_belt/run.py
```

The component has one clock, an explicit reset, two completion ports with a frozen priority, two read ports, and a global commit enable.
At an enabled edge, only valid completions insert, older entries advance by the number inserted, and overflow past the eight entries is discarded.
Reads observe the pre-edge state, and a disabled commit freezes every entry.

The runner drives a schedule through iverilog and compares every entry and both read ports against `reference.py`, an independent transition model.

| Schedule | Coverage |
| --- | --- |
| `fill-overflow` | Nine inserts into eight entries and the discarded oldest value |
| `paired-insert` | Two completions in one edge and a single completion after them |
| `frozen-and-reset` | A disabled commit with pending completions, then a reset in the same edge as a commit |
| `wide-64` | The 64-bit configuration |
| `cap4-fill` | The four-entry capacity variant with its own module and two-bit selects |

Six controls are detected: a broken shift chain, an insert into the tail slot, an advance without a completion, a reversed simultaneous order, an off-by-one age read, and a stale entry that survives reset.

The results are simulation results only. The lane makes no throughput, timing, or physical claim.

### Boolean circuit profile

The opt-in lane admits a frozen acyclic graph of two-input Boolean gates.

```sh
python3 validation/bool_circuit/run.py --fixture validation/bool_circuit/all-gates.json
python3 validation/bool_circuit/run.py --fixture validation/bool_circuit/incrementer.json \
  --out validation/bool_circuit/receipt-incrementer.json
```

Each gate carries a four-bit truth table, and the lookup index is `(a << 1) | b`.
Constants, fanout, reconvergence, and ordered outputs are part of the schema.
The bounds are 12 inputs, 16 outputs, and 64 nodes.

| Fixture | Inputs | Outputs | Nodes | Result |
| --- | --- | --- | --- | --- |
| `all-gates.json` | 2 | 16 | 16 | C and RTL match the reference on every input |
| `incrementer.json` | 4 | 4 | 8 | C and RTL match the reference on every input |

The reference evaluator in Python is separate from both emitters.
A bit-packed batch emitter exists beside the scalar path: lane `i` of each 64-bit word carries batch item `i`, and the output words keep the same lane order.
A boundary check compares the batch against the scalar evaluator at 0, 1, 63, 64, and 65 lanes.
Six emission controls patch the generated C after emission.
The truth-table index is transposed, the input ports are swapped, the last output is dropped, a NOT gate is masked with AND, one gate changes after emission, and the batch lane shift becomes `lane + 1`.
Each mutation must produce a mismatch, or a nonzero boundary count for the cross-lane case.
A control that does not apply to a fixture records `absent`.
Each lane must equal the scalar result, and every lane past the requested count must stay zero, so padding cannot leak into a neighbouring batch.
The batch path uses defined unsigned operations, an explicit lane mask, and an immediate return for a zero-length batch.
The emitters compile real C with the host compiler and simulate real Verilog with iverilog.
Every Boolean input is checked for the scalar C, the bit-packed batch C, and the RTL, so the executable conformance is exhaustive for the profile.

Six invalid controls are refused: a duplicate id, a missing reference, a cycle, an invalid truth table, a binding drift, and an over-bound input list.
The Yosys miter is separate evidence: `all-gates` is proven, and `incrementer` is unproven and reported as unknown.

The receipt pins the fixture digest, the schema revision, the runner digest, the declared interface encodings, and the compiler, simulator, and Yosys versions.
The report separates four counts: trainable parameters, which are zero for a frozen discrete circuit, declared graph nodes, emitted operations, and the generic synthesized cells from a Yosys `synth` pass.
`all-gates` reports 16 nodes, 32 emitted operations, and 12 synthesized cells. `incrementer` reports 8 nodes, 12 operations, and 7 cells.
These counts describe the emitted circuit only. They establish no physical frequency, energy, or layout measurement.
The lane covers the frozen discrete function only.
Export parity is not a claim about any training model.

The hardware/source-closure integration in the RTL equivalence lane is not wired yet.
That lane fixes a 64-bit port interface, and a Boolean-network profile needs a parametrized port check and a new contract function.
The CIRCT route belongs to #126.

### Related work: C-to-Rust equivalence proofs

Harmonic reports an Aristotle workflow that rewrites Bitcoin Core's C signature parser in Rust and proves the Rust implementation equivalent to the C reference.
The [announcement](https://x.com/HarmonicMath/status/2123095534433141160) is the public source, and the claims are the authors' own and unverified here.

The claim extends the hosted RTL adapter in #91 and the C-to-Rust migration checks in #117.
Both lanes freeze the build inputs and state the translation coverage, so the reported workflow would map to a bounded fixture: one pinned C parser or codec with an equivalence-proof replay under an independent audit.
The reported workflow needs the hosted Aristotle service, which the lab does not call.
No fixture, proof, or service pin is added.
This note is related work only, and it adds no lane.

### Application obligation catalog

The determinism extension carries five application obligations in `extensions/determinism/obligations.json`.
Each entry binds the implementation source digest, the reference and corpus digests, the caller purpose, the preconditions and postconditions, the admitted inputs, the integer and error semantics, the proof profile, the negative control, and the evidence list.
The five entries are `signed-scale`, `mix64`, `slice-range`, `packed-fields`, and `saturating-counter`.
The last three are new kernels added to the Rust, C, and Go implementations and to the Python reference, and the corpus covers five-by-five boundary inputs for each.

Check the catalog:

```sh
python3 extensions/determinism/check_obligations.py
```

The checker refuses a missing entry, a stale source digest, an unknown proof status, a proved entry without evidence, and an incomplete control.
A stale digest reports `reference.py: stale digest` and the run exits nonzero.

One entry is proved: `saturating-counter`.
The theorem `satAdd_capped` states that the capped sum equals the minimum of the sum and the maximum word.
It rides the Lean corpus as `application-saturating-counter-positive`, and the official export and Nanoda both accept it.
The paired type mutation is rejected by both checkers.
The evidence entry binds the theorem source digest, the case ids, and both checker verdicts.
All five negative controls are implemented.
`contracts.rs` carries one fault configuration per kernel: `fault_shift`, `fault_mix`, `fault_slice`, `fault_pack`, and `fault_saturate`.
Run a control with `--fault <mode>`, and each run reports a mismatch against the reference.
The mismatch counts are 24, 36, 18, 16, and 10.
A second entry is proved: `slice-range`.
The three theorems pin the valid end and both rejection sentinels, and the corpus accepts all three through both checkers.
A third entry is proved: `packed-fields`.
The high and low decoders recover the masked fields, and the packed word fits 64 bits.
A fourth entry is proved: `signed-scale`.
The theorem `shiftRight_fdiv` states that an arithmetic shift equals floor division by the power of two, and `scaleWord_eq_fdiv` applies it to the two's-complement value.
A fifth entry is proved: `mix64`.
The theorem `mix_matches_spec` links the 64-bit finalizer to an explicit wrapping specification in `Nat`.
All five obligations are proved, and all five controls are implemented.
Sampled agreement over the corpus is separate from a theorem over all admitted inputs, and the receipt says so.
The [receipt](../extensions/determinism/obligations-receipt.json) keeps the counts.

### Boolean interaction fabric pilot

The opt-in lane runs a fixed-topology synchronous fabric: two input channels, a NAND cell, a duplication cell, a rendezvous NAND, and an output sink.
The wiring never changes during a job.
One arbiter commit runs per clock cycle.

```sh
python3 validation/rtl_fabric/run.py
```

The runner compiles `fabric.v` and `tb2.v` with iverilog, runs six scenarios, and compares every printed register against `reference.py`, an independent transition model.
The model reads the recorded input columns and applies its own rules, so a wrong RTL state update cannot pass.

| Scenario | Inputs | Result |
| --- | --- | --- |
| both-one | 1 and 1 together | 1 |
| x-only | 1 then 0 | 0 |
| y-only | 0 and 1 together | 0 |
| y-first | 1 after 0 | 1 |
| both-zero | 0 and 0 together | 0 |
| reset-mid-job | reset during the job | no result |
| reset-after-nand | reset after the NAND commit | no result |

After a reset edge, every occupancy bit must be clear, and the reference is not applied to the post-reset remainder.

The controls rebuild the fabric or the harness with one change and require detection.
Eight controls are detected: a wrong NAND, an omitted duplication, a changed adjacency, a premature output, a duplicate output, a dropped input, a stale state after reset, and a lying display.
Each detection names the first differing field or the wrong output sequence.

The [receipt](../validation/rtl_fabric/receipt.json) keeps the scenarios, the controls, and the cycle counts.
The lane covers single-clock simulation only, and it makes no synthesis, timing, energy, or physical claim.
The commit sequence is part of the check.
`both-one` must commit `load-a`, `load-b`, `nand`, `dup`, `join`, `publish`.
`y-first` commits `load-b` first, so the port selection follows the arrival order.
A swapped-priority control is detected through that sequence.

The receipt pins the SHA-256 of the fabric, the testbench, and the reference, the arbiter rule text, the clock and reset parameters, the cycle bound, and the iverilog version.

### Egglog scalar candidates

The opt-in egglog lane runs the frozen rewrite rules over a four-expression corpus, extracts one candidate per entry, and checks the original/candidate LLVM pair with the pinned Alive2 checker. The lane is default off.

Run:

```sh
python3 nix/setup-egglog.py
python3 validation/egglog_candidates/run.py \
  --out validation/egglog_candidates/receipt.json
```

The egglog checkout pins `d89bc58a` and builds without the mimalloc allocator, which fails to link on this host.
The frozen rules cover the wrapping equivalences: strength reduction, identities, and self-inverse operations.
The three strategies run the same tasks: identity, one greedy pass, and ten egglog iterations.
The receipt records the search time per strategy, the emitted code size, and the extracted candidate.
Every candidate pair passes the pinned checker and the sixteen boundary pairs agree with the wrapping oracle.
The five controls must fail: an unsound rule, a wrong constant, an omitted final operation, width drift, and a stale retained module.
The two held-out entries run the same frozen rules and costs after the selection.
Their frozen candidates keep the verified relation, and the negative result stays recorded.
The bounded continuation decision: more rules need their own tuning corpus first.

The [receipt](../validation/egglog_candidates/receipt.json) records the candidates, outcomes, and limits.
The LLVM-pair result does not prove the source-to-expression translation. The lane stays default off.

### Solver configuration comparison

The opt-in comparison runs a curated upstream corpus whose fixtures carry the borrow-checker configurations as revisions. The lane is default off.

Run:

```sh
compiler-lab validate conformance \
  --mode compiletest \
  --rust-checkout .tools/rust-src-nightly-8 \
  --rust-revision f7d782a3be46d6bb4b9792fe69a61db389ba1769 \
  --suite-filter tests/ui/nll/polonius \
  --toolchain nightly-2026-08-20 \
  --solver-expect validation/solver_compare/manifest.json \
  --out validation/solver_compare/receipt
```

The nightly pin is 1.100.0-nightly at f7d782a3b. The checkout matches that nightly.
Each fixture revision carries its own explicit flags, so the pinned harness owns the mode definitions.
The manifest records the per-revision classification from the fixture's own check-pass evidence.
The report records each revision's explicit flags, classification, and harness verdict.
The comparison demands the harness result ok for every declared revision.
It also derives each classification from the fixture and refuses an altered manifest entry.
The corpus holds nine acceptance expansions, three same-rejection controls, and two accepted baselines.

The [receipt](../validation/solver_compare/receipt/report.json) records the per-revision verdicts and the classifications.
The [altered-classification control](../validation/solver_compare/receipt/control-altered-classification.json) fails as intended.
The [missing-flag control](../validation/solver_compare/receipt/control-missing-flag.json) fails when a bogus flag reaches every cell.
The [replay](../validation/solver_compare/receipt/replay.json) reproduces the classified relation from the retained request.
The [identity mismatch](../validation/solver_compare/receipt/replay-identity-mismatch.json) is refused before execution.
The corpus is finite. Passing does not establish borrow-checker or trait-solver soundness.

### Native-tool adapter conformance

The opt-in check classifies native-tool adapter records from their transport, process, operation, evidence, and binding state. It never reads a producer PASS string as acceptance.

Run:

```sh
compiler-lab validate adapter-conformance \
  --manifest validation/adapter_conformance/manifest.json \
  --out validation/adapter_conformance/receipt
```

The manifest holds twenty-seven authored records across the debugger, replay, and sanitizer paths.
Each case names its expected interpretation.
The classifier keeps these classes distinct: accepted, domain-failed, recording-retained, operation-incomplete, timeout, cancelled, unsupported-platform, cleanup-failed, tool-missing, incomplete, binding-mismatch, isolation-missing, and advisory.
A text-only record is advisory. A transport success with a reported defect is a failed domain check.
The bindings must match the frozen subject, artifact, trace, tool, query, event, and profile identities.
A requested isolation boundary that the record does not cover is nonaccepting.
A required instrumentation stays complete, partial, weakened, or unavailable, and a build without it is nonaccepting.
`--verify` re-derives the classifications from a retained bundle and refuses a changed record.

The [receipt](../validation/adapter_conformance/receipt/report.json) records each case, its stages, and the classification.
The fixtures are authored from the pinned source observations, not from reproduced upstream defects. The lane stays default off.

### LLVM pair checking

The opt-in llvm-pair lane admits caller-supplied LLVM IR pairs and checks the requested relation with the pinned Alive2 checker. The lane is default off.

Run:

```sh
compiler-lab validate llvm-pair \
  --request validation/llvm_pair/pilot/sound/request.json \
  --alive-tv .tools/llvm-translation/bin/alive-tv \
  --out validation/llvm_pair/pilot/sound/retained
```

The checker runs on the exact retained modules in the requested direction.
An equivalence request checks both directions.
The `validation/llvm_exec/receipt.json` lane runs frozen loop-free integer fixtures through `lli` and the native `llc` and `clang` output.
The high-bit truncation control returns `1` where the full-width reference returns `1099511627777`.
`llvm-reduce` reproduces the reduced subject at nine lines.
The `llubi` interpreter is absent from LLVM 21.1.8.
The exclude policy bounds the obligation to concrete inputs, and the checker skips undef and poison inputs.
The preserve-symbolic policy keeps them in the obligation and skips the native replay.
The symbolic profile waives only the shapes the native replay alone refuses.
A checker refutation with a concrete counterexample replays on both retained modules.
A symbolic witness stays symbolic, and the lane never fabricates its inputs.
The pilot holds a sound pair, a refuted control with a fresh replay, and one directional pair checked both ways.

The [pilot receipts](../validation/llvm_pair/pilot/) retain the requests, bindings, modules, and reports.
The mode does not claim preprocessing or machine-code correctness. The lane stays default off.

### Upstream compiletest suite profiles

The opt-in compiletest mode admits the suite families mir-opt, codegen-llvm, assembly-llvm, codegen-units, debuginfo, and coverage beside the existing ui, incremental, and run-make filters. The lane is default off.

Run:

```sh
LINKER=<pinned gcc wrapper> compiler-lab validate conformance \
  --mode compiletest \
  --rust-checkout .tools/rust-src \
  --rust-revision <40 character commit> \
  --suite-filter tests/mir-opt/remove_never_const.rs \
  --compiletest-control validation/compiletest-controls/mir-opt/remove_never_const.rs \
  --llvm-filecheck .tools/lane-tools/llvm/bin/FileCheck \
  --llvm-config .tools/lane-tools/llvm-merged/bin/llvm-config \
  --out validation/compiletest/receipt
```

Each suite declares an evidence kind and its prerequisite tools.
The probe records each required tool path and version. A missing tool yields an explicit unavailable cell.
The checkout pins `b940084d7eb6a299eb4bfeb8e34901bc051e7ac4` and its suite names come from that checkout, not from the guide.
The coverage cell uses the sysroot llvm-tools, because the profile raw format must match the compiler.
The pinned checkout runs on the nix stage0 compiler.

The pilot receipt holds two mir-opt checks, two codegen-llvm checks, one codegen-units check, and one coverage check with both modes, each at O0 and O2.
The eight controls carry wrong expectations and fail under the same harness, and the checkout stays clean.
The assembly-llvm suite has no native darwin fixture and is not admitted on this host.
The debuginfo suite is unsupported here because the stage0 compiler emits no debug info.
The coverage-run mode and the debugger checks need a compiler with matching tool support.

The [receipt](../validation/compiletest/receipt/report.json) records the results, profiles, prerequisites, and controls.
A `--compiletest-replay <dir>` run checks the checkout, revision, toolchain, filters, and controls against the retained request.
It compares every cell outcome, summary, and control with the retained report.
A mismatched identity is refused before execution.
The mode does not claim complete upstream coverage. The lane stays default off.

### LLVM pass pipelines

The opt-in lane runs frozen pass pipelines over one integer function and submits each pair. The lane is default off.

Use LLVM 21.1.8 `opt`, `llc`, and `clang` on `PATH`, and build `target/debug/compiler-lab`.
Save a reference that includes the held-out `mul` case:

```sh
python3 validation/llvm_pipelines/run.py --held-out \
  --out runs/llvm-pipeline-receipts/reference.json
```

Replay the same fixtures with a distinct output:

```sh
python3 validation/llvm_pipelines/run.py --held-out \
  --replay runs/llvm-pipeline-receipts/reference.json \
  --out runs/llvm-pipeline-receipts/fresh.json
```

The runner reads the reference once before it clears `runs/llvm-pipelines/`.
Keep the reference outside that directory.

If the output names the reference, replay stops before cleanup.
This check includes the default output, symbolic links, and hard links.

The input is one two-i64 add function at x86_64.
The identity, mem2reg, and simplifycfg candidates agree on 16 boundary pairs.
No independent relation checker runs on this host, so those results stay unverified.
The default O2 pair is unsupported because the derived `local_unnamed_addr` attribute is outside the profile.
The declared `sub` control is refuted as expected.
The malformed IR and invalid pipeline controls are rejected.

The `sizes` block records x86-64 object file sizes in bytes.
The O2 opt time is 0.021 s; the candidate times are about 0.011 s.
The host is arm64, so the runtime uses an arm64 object profile.
The arm64 harness builds and runs all four objects; each output is 8.
The identity takes 0.31 s; the other three take about 0.18 s.
The x86_64 size profile and the arm64 runtime profile stay separate.

The held-out `mul` function runs the same four pipelines.
The identity, mem2reg, and simplifycfg pairs are unverified; the O2 pair is unsupported.
The [earlier receipt](../validation/llvm_pipelines/receipt.json) records both fixtures and their object file sizes.

Replay compares the schema, input, outputs, pair results, controls, and held-out observations. It excludes elapsed times.
If the reference includes `function_bytes`, replay also compares that block. Older references do not establish a function size or digest.
If you omit `--held-out` for a reference that includes `mul`, replay writes the fresh receipt and exits with `replay mismatch: held_out`.
Agreement means that the observations match. It does not prove equivalence.

The lane stays default off.

#### Named function bytes

The runner uses `llvm-readobj` beside `llc` to measure the x86-64 ELF objects. Use `--llvm-readobj PATH` to select another inspector.
`function_bytes.settings` identifies the target, data layout, tools, and flags. The arm64 execution profile uses different objects.

In `function_bytes.fixtures`, each entry identifies the source fixture and one object per pipeline.
Each object row records the pipeline, input IR digest, object digest, and file size.
The inspector needs one defined function symbol with a nonzero extent inside an executable section.
It records the section size, function offset, function size, digest of the exact bytes, and relocations inside the function.

An absent or invalid symbol gives `unavailable`, not the section size. A readable object keeps its file size and digest.
`vs_identity` compares the same entry under the same code generation settings. It compares size and digest separately.

LLVM 21.1.8 results:

| Pipeline | Object bytes per fixture | `add` function bytes | `mul` function bytes |
| --- | ---: | ---: | ---: |
| Identity, `mem2reg-instcombine`, `simplifycfg-instcombine` | 760 | 5 | 8 |
| `default<O2>` | 520 | 5 | 8 |

All four function digests matched within each fixture. Equal relocatable bytes do not prove equal linked behavior or speed.

### Native vector loops and tails

The opt-in [batch profile](../validation/native_vector_batches/run.py) checks an unsigned map over 116 input pairs.
It uses the ordered inputs from scalar seed 17 at size 3 and fixes the three arithmetic steps in the [case](../validation/native_vector_batches/case.json).
The runner replays the case before compilation and compares the current model with the [frozen words](../validation/native_vector_batches/expected.json).

Use `target/debug/compiler-lab`, native Clang, and Python 3 with PyYAML 6.0.3:

```sh
python3 validation/native_vector_batches/run.py
```

Only the batch source lets Clang inline the scalar body. The ordinary scalar emitter does not change.
Both builds use the same batch loop, target, and separately compiled harness.
The vector build uses `-O3`. The scalar control adds `-fno-vectorize -fno-slp-vectorize`.

For each runtime length from 0 through 116, the harness starts with a fresh output buffer.
The checker compares every requested word with the model. It also checks the entire untouched suffix and both guard words.
The wrong-word controls change the last requested word or the first suffix word at length 9.

The [receipt](../validation/native_vector_batches/receipt.json) records the sources, commands, objects, executed binaries, and optimization records by digest.
`semantics` describes the output checks. `vectorization` needs a successful Clang remark for the exact function, file, line, and column.
If both builds match the model but Clang does not report vectorization of the loop, the runner reports `not-vectorized` instead of coverage.

On arm64 Darwin, Clang 21.1.8 reported width 2 and interleave count 4 for `lab_batch`. The scalar control had no such record.
The two-loop control rejected the second loop's record as evidence for the first loop in the same function.
These checks do not measure speed or prove memory safety.

New runs write `runs/native-vector-batches/receipt.json`. Its `work` field names the directory with the complete word traces and compiler records.

### HotSpot method compilation

The opt-in [Java profile](../validation/hotspot_method/run.py) checks scalar seed 17 at size 3.
Use the debug CLI, Python 3.11 or later, and a HotSpot JDK with C2:

```sh
python3 validation/hotspot_method/run.py
```

Use `--jdk` to select a JDK home instead of `java` on `PATH`.
The runner checks the case and the 116 ordered model words against their frozen digests.
It compiles `Case.java` once and checks the `Case.class` digest before and after each launch.
Each process has separate stdout, stderr, and XML files. A result line must contain one unsigned decimal word.

The [HotSpot 21.0.11 receipt](../validation/hotspot_method/receipt.json) separates `semantics` from `compilation`:

| Launch | Model words matched | Normal C2 installation for `Case.generated(long, long)` |
| --- | ---: | --- |
| Interpreter (`-Xint`) | 116 of 116 | None in the log |
| Default | 116 of 116 | None in the log |
| Forced C2 | 116 of 116 | Compile ID 1. The runtime recorded an uncommon trap and then marked the entry not entrant. |

The forced launch uses `-Xcomp -Xbatch -XX:-TieredCompilation` and limits compilation to `Case::generated`.
Only a normal `nmethod` for `Case generated (JJ)J` with compiler `c2` counts as an installation.
A queued task, an on-stack replacement entry, or a compiler plan for a trap does not count.
The checker reads runtime events from a complete log for the same process and joins them by compile ID.

The absence of a separate entry does not exclude inlining. An installation record does not identify which input rows used that entry.
The runner writes `runs/hotspot-method/receipt.json`. Its `work` field names the directory with the class, commands, result streams, and complete logs.

### xDSL SMT pair and PDL checks

The opt-in lane checks integer xDSL pairs and PDL rewrites with the pinned xDSL SMT closure. The lane is default off.
The closure is xdsl-smt dd302350, xdsl 0.48.3, and z3 4.15.1.0.

Install:

```sh
nix shell nixpkgs#python312 -c python3 nix/setup-xdsl-smt.py
```

Run:

```sh
python3 validation/xdsl_smt/run.py --tools-root .tools/xdsl-smt \
  --source .tools/xdsl-smt-src --out validation/xdsl_smt/receipt.json
```

The pair cases cover identity, a constant simplification, and a wrong substitution.
The i8, i32, and i64 identity cases cover the small and wide bitvectors.
The wrong substitution yields a z3 model. A concrete witness at inputs 1 and 1 gives 2 before and 1 after.
The addi PDL case verifies 5 of 8 patterns and is reported as omitted.
The select and divsi rewrites are unsound. The fptosi rewrite is unsupported. The first-pattern copy is omitted.
The renamed overflow attribute is rejected by the lane's frozen attribute list.
The max-bitwidth 32 case is skipped because it is below 64.
The wrong-width pair is rejected by the solver sort check.
The controls cover malformed IR, a missing z3 binary, and a timeout.

The [receipt](../validation/xdsl_smt/receipt.json) records the release, profile hash, tools, fixtures, commands, SMT, models, witness, full outputs, trust, and controls.
`--replay` checks the release, profile hash, tools, fixtures, cases, controls, and summary.
The lane's result is SMT solver evidence. It is not a kernel proof.
The lane does not cover loops, memory, tensors, or floating point.
The tool omits three addi patterns. The renamed attribute is rejected by the lane, not the tool.
The report keeps the parser, lowering, and solver trust separate.

### Dylint effect and proposal pilot

The opt-in lane runs a pinned Dylint effect lint and two small proposal lints. The lane is default off.
The source is the Dylint v6.4.0 example under Apache-2.0 or MIT. The [licenses](../validation/dylint/LICENSES/) are retained.

Install the pinned toolchain and binaries:

```sh
python3 nix/setup-dylint.py
```

Run:

```sh
python3 validation/dylint/run.py --dylint-root .tools/dylint \
  --out validation/dylint/receipt.json
```

The [fixture](../validation/dylint/fixtures/src/main.rs) starts with a `café` comment and includes the upstream bad and good callers.
The effect lint reports 5 warnings at lines 33, 38, 42, 98, and 104.
The manual-answer lint reports one warning with a `42` suggestion at line 175.
The parts lint reports one warning at line 179 with two `2` and `3` suggestions.
The [receipt](../validation/dylint/receipt.json) records the toolchain, libraries, commands, findings, suggestions, storage, and controls.

The controls cover an empty library, a compile failure, a denied severity, a timeout, an absent toolchain, a missing library, and malformed output.
A one-MiB storage limit is a separate control.
The empty library yields no effect or proposal findings, so the expected count fails.
The denied severity exits nonzero and keeps the 5 effect findings.
The proposal gate applies the manual suggestion to a copy with the Unicode prefix. The original and suggested programs print 42.
The gate checks the source-fuzz screen on the suggested source.
A `43` replacement prints 43 and is rejected.

The gate accepts one `MachineApplicable` edit for the declared file. It checks the complete source digest before it uses the UTF-8 byte offsets.
A suffix change returns `stale-source` without edited text. The parts diagnostic fails as ambiguous.
The crash control writes one valid message and exits nonzero, and the lane refuses it.

Run the built-in rustc control without Dylint:

```sh
python3 validation/dylint/run.py --rustc-only --out runs/dylint/e0384.json
```

The pinned compiler reports `E0384` and suggests `mut ` after a Unicode comment. The gate applies that insertion to a copy.
The edited program must exit zero and write exactly `42\n`. The report retains the original diagnostic, edit span, source digests, output bytes, and stale verdict.

`--replay <receipt>` reruns the diagnostics and checks the toolchain, library, profile, fixture, command, and findings identities.
`--max-storage-mib 1` reports `storage-limit` for the work directory.
The default limit is 4096 MiB.

The effect lint's loop, cross-crate, and work-limit gaps remain outside the completeness claim.
The proposal gate uses the source-fuzz screen and this lane's behavior check.
The lane does not run a bulk fix.
The live controls remain open.
The source and fixture provenance are recorded in the [readme](../validation/dylint/README.md).

### YARPGen differential corpus

Build the pinned generator:

```sh
git clone https://github.com/intel/yarpgen .tools/yarpgen
git -C .tools/yarpgen checkout a65fa1d79f9860546a858f14733a1621c9c01c84
nix shell nixpkgs#cmake -c cmake -S .tools/yarpgen -B .tools/yarpgen/build
nix shell nixpkgs#cmake -c cmake --build .tools/yarpgen/build -j
```

The opt-in corpus generates eight multi-file C++ programs.
It compiles each program at `-O0` and `-O2` with clang 21.1.8.
The programs print one 64-bit hash of their global state.
Every seed produces the same hash at both levels.

```sh
python3 validation/yarpgen/run.py \
  --yarpgen .tools/yarpgen/build/yarpgen \
  --out validation/yarpgen
```

The profile is arm64 macOS with `--max-array-dims=1`.
The host cannot link the default array profile.
The x86-64 Linux arm was not attempted.
The [receipt](../validation/yarpgen/receipt.json) records the generator and
compiler identities, options, commands, source hashes, binary hashes, and outputs.
The retained sources are in `validation/yarpgen/seed-*`.

Three controls pass.
A runner fault changes one hash and reports a discrepancy.
A compiler crash preserves its signal identity.
`--replay` rebuilds from the retained sources without the generator.
`--expect` checks the recorded identities before a new run.

A hash agreement covers one observer, not all program state.
A discrepancy is not automatically a compiler defect.
The corpus is small and is not a defect-count claim.
The default lanes stay unchanged.

### Memory validity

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

`--check-lifecycle` applies the finite lifecycle model to each captured command.
`memory` checks validity before native compiler comparison.
Miri defaults to `nightly-2026-10-19`.
`--detector address` selects AddressSanitizer.
`--miri-sysroot` uses a prepared sysroot without changes.
`--miri-seeds` selects the Miri scheduling seeds, and the default is 0.
`--miri-borrow-models` selects `default` or `tree-borrows`.
`--miri-provenances` selects `permissive` or `strict`.
The borrow-model list must include `default`.
The provenance list must include `permissive`.
`--miri-targets` adds Miri target triples after the detector host target.
The host target stays first, because the native comparison needs it.
The compatibility cell is the host target, seed 0, the default model, and permissive provenance.
The seed list must include 0.

The lane runs each case under every target, seed, model, and provenance.
Each case report holds one cell for each combination.
A cell names its target, seed, model, provenance, validity, outcome, and optional note.
A completed cell names its state `completed`.
An unsupported target or missing expectation names its state `unsupported`.
A timeout or storage stop names later cells `unattempted`.
The stop detail names the case where the matrix stopped.
A rejected or stopped cell retains a replay descriptor under `replay/`.
The descriptor names the source, contract, target, seed, model, provenance, flags, detector identity, and process result.
A repeat run used two seeds, both models, and both provenance policies.
It produced the same case outcomes and 88 cell states.
A prepared sysroot must hold `lib/rustlib/<triple>/lib` for a target.
Set `MIRI_SYSROOT` and run `cargo miri setup` for the host.
Run `cargo miri setup --target <triple>` for each cross target.
For example, a s390x run records pointer width `64` and endian `big`.
`target_layout` prints `64:big` on that target.
The native comparison still runs on the host cell only.
A missing target library makes each of its cells `unsupported`.
An explicitly requested target must pass its compatibility cell.
Otherwise the report cannot pass.
Each non-host target needs a recorded expected line.
The `target_layout` fixture prints pointer width and endianness.
An imported case can set `target_expected_stdout` for each triple.
An empty expected map uses `expected_stdout` for every target.
The native comparison uses the host compatibility cell.
A non-host result never enters native equality checks.
A model or provenance rejection is a model difference, not a compiler defect.
A nonzero seed rejection is a seed difference, not a compiler defect.
The case stays unverified, and the report cannot pass.
`provenance_safe` passes under both provenance policies.
`provenance_int_to_pointer` casts an integer to a pointer.
Permissive provenance accepts the cast. Strict provenance rejects it as an unsupported operation.
The lane records that rejection as a provenance model difference.
`alias_model_write` writes through a raw pointer after a shared reborrow.
Stacked Borrows accepts the write. Tree Borrows rejects it.
The lane records that rejection as a model difference.
`seed_address_control` branches on one allocation address bit.
Seed 0 takes the safe path. A nonzero seed can take the unsafe path.
The lane records that rejection as a seed difference.
The report detail names the failing seed.
Each Miri command passes `COMPILER_LAB_MIRI_SEED` with the current seed.
A timeout or storage stop ends further detector and native case work.
The report keeps completed cells and records later cells as `unattempted`.
`detector.targets` records each triple, host flag, sysroot path, library availability, target layout, and setup output.
The target layout names the pointer width, endianness, and LLVM data layout.

A failed sysroot setup names the first error line and points at the recorded target entry.
An unpinned detector toolchain refuses with a dated example.

`--case-manifest` imports sources with explicit validity contracts.
The lane resolves the manifest path and captures its bytes once.
It retains those bytes in `import-manifest.json` and uses them for case admission.
A later input-file replacement cannot change the selected cases, validity contracts, or expected output.
Source paths resolve relative to the captured manifest's resolved directory.
An invalid captured manifest still retains its original bytes for the refusal report.

Import reads stop at one MiB plus one byte.
The lane refuses larger inputs before detector setup, even if a file grows after the metadata check.
Complete UTF-8 input at one MiB remains eligible.

On Unix, the input open uses nonblocking mode and refuses a final symbolic link.
The lane checks regular-file type and size on the same open file handle.
A FIFO or symbolic-link substitution reports `harness_error` before detector setup.
A FIFO needs no writer for this refusal.

The detector, O0 reference, and O2 candidate enable debug assertions and overflow checks.
Optimization alone must not change `cfg(debug_assertions)` or overflow behavior.
Reports retain the flags in `request.program_flags`.
ASan also records the flags in `detector.flags`.
Miri uses explicit Cargo development-profile settings.
The detector command uses the pinned toolchain bin and fixed system tool directories on PATH.
It does not inherit the ambient PATH or CARGO_HOME.

The native reference and candidate builds use a Cargo home inside the session.
The native reference and candidate builds use `LINKER` as the rustc linker.
`LINKER` defaults to the `cc` found on the configured PATH.
An absolute `LINKER` pins the linker when the PATH is not trusted.
The toolchain report records the C compiler, linker, and tool paths.
Source-failure exports retain the flags for fresh replay.

Valid-case acceptance needs the exact expected stdout and empty stderr.
A successful detector execution with unexpected stderr stays unverified.
For Miri, this rule also applies to Cargo diagnostics.
Reports retain the process result.
The lane does not start native comparison.

Expected stdout uses UTF-8 bytes.
The detector and native checks compare byte evidence, not lossy display strings.
A non-UTF-8 detector result cannot match expected text and keeps validity unknown.
That case has no native comparison or compiler-defect claim.
The report retains raw non-UTF-8 bytes and the original process status.
A genuine UTF-8 replacement character remains eligible.


Detector rejection needs a normal exit with code 1 and the mode-specific diagnostic.
`request.detector_error_exit_code` records the fixed rejection code.
ASan runtime options explicitly set `exitcode=1`.
A signal or unexpected exit code cannot qualify, even with a detector error prefix.
The invalid control cannot pass or start native comparison after those outcomes.
The refusal detail names the unexpected code or absence of an exit code.

A detector observation needs complete captured stdout and stderr.
Each pipe has a one MiB byte bound.
Truncation keeps validity unknown and reports `unverified`, even when the retained prefix names a detector error.
The report retains the original process result and names the case and capture limit.
No native comparison starts for an incomplete observation.
A complete observation at the byte bound remains eligible.

A memory pass names its case count and the identity checks that held.
A memory refusal detail ends with one full stop.

The retained Rust source must match `source_blake3` before and after each compiler or program execution.
A final check covers every case before report acceptance.
The source must remain a regular file of at most one MiB.
A changed, missing, or symbolic-link source reports `harness_error` and cannot establish a compiler defect.
Reports retain all completed process observations.
Timeout and storage stops keep their existing outcomes.

Each Miri case also freezes `miri_manifest.path`, `miri_manifest.blake3`, and `miri_manifest.bytes` from its generated `Cargo.toml`.
The lane checks this manifest before detector dispatch, after detector execution, at native compiler boundaries, and before final admission.
Changed, missing, symbolic-link, FIFO, or directory manifests report `harness_error` and clear detector validity and compiler-defect claims.
Completed detector and native process observations remain in the report.
Timeout and storage stops keep their existing outcomes.
AddressSanitizer cases retain no Miri manifest identity.


Each memory case retains optional `detector_artifact`, `reference_artifact`, and `candidate_artifact` records.
Each record names the regular executable path, BLAKE3 digest, and byte count before execution.
The lane checks each artifact after its execution and every retained artifact before final acceptance.
A changed, missing, or symbolic-link artifact reports `harness_error`, unknown validity, and an unverified verdict without a compiler-defect claim.
The original artifact identity stays in the report.
Miri has no native detector artifact.

The detector compiler must retain `detector.toolchain.rustc_blake3`.
Miri also checks `detector.toolchain.cargo_blake3`, `detector.miri_blake3`, and `detector.cargo_miri_blake3`.
The lane checks these digests before dispatch, after detector commands, at native comparison boundaries, and before successful admission.
It also checks Miri tools before and after sysroot setup.
A tool alias remains valid if it resolves to a regular file with the frozen digest.
Changed, missing, or nonregular frozen tools report `harness_error` and preserve recorded process output.

The native reference compiler must retain `reference.rustc_blake3`.
The native candidate compiler must retain `candidate.rustc_blake3`.
The lane checks both before native comparison, after each native compile and execution, and before successful acceptance.
A shared compiler path and digest need one hash check at each boundary.
A failed identity check clears detector validity and compiler-defect claims, but retains original identities and completed process observations.

The candidate codegen backend must retain `selection.backend.blake3` from `compiler.json`.
An optional codegen library must also retain `selection.library.blake3`.
The same native boundaries check these libraries and reject changed, missing, or nonregular files as `harness_error`.
Valid library aliases and resource-stop outcomes remain intact.

The lane also checks every recorded `selection.sysroot_files` digest at those native boundaries.
A changed, missing, or nonregular sysroot library cannot satisfy the frozen candidate identity.
Sysroot identities retain the selected entry path instead of the resolved library target.
Each later check reads that entry again, so a changed symbolic-link target cannot keep the old identity.
A new target with identical bytes remains valid.

The same boundaries reject new target library entries outside the recorded `selection.sysroot_files` list as `harness_error`.
The filename check covers `.a`, `.dll`, `.dylib`, `.lib`, `.o`, `.rlib`, `.rmeta`, and `.so`.
Nonlibrary alias data files remain valid.

A timeout or storage stop ends further detector and native case work.
The report preserves the resource outcome, completed observations, and unexecuted case records.
Initial tool discovery keeps its existing unavailable outcome.


These checks bind source, Miri manifest, detector tool, native compiler, codegen library, and executable bytes at stage boundaries.
They do not form an OS security sandbox or an atomic execution attestation.
File hashes do not identify resident process memory.

Reports separate detector rejection, control failure, reference invalidity, and candidate defect.
The invalid control must fail.
Scheduled Linux and Darwin jobs need four valid fixtures and rejection of the invalid-heap control.
CI retains setup logs and evidence for fourteen days.
Miri checks selected executions under its memory model, not validity for all inputs.

### Related work: concurrent correctness witnesses

[arXiv:2611.23792](https://arxiv.org/abs/2611.23792) presents a framework for validating concurrent correctness witnesses with ghosts by thread-modular abstract interpretation.
The framework separates a checking phase, which establishes the semantic content of the ghost instrumentation, from an exploitation phase that uses resource invariants and phase ghosts to guide validation.
The paper's authors are Schwarz, Ang, and Mathur, and the extended version targets POPL '27.

The claim complements the external proof admission in #160 and the proposed weak-memory litmus lane in #263.
The arXiv record publishes no checker artifact link, so the lab pins no checker and runs no witness validation.
A bounded check waits for public checker artifacts.
This note is related work only, and it adds no lane.

### Related work: concurrent correctness witnesses

[arXiv:2611.23792](https://arxiv.org/abs/2611.23792) presents a framework for validating concurrent correctness witnesses with ghosts by thread-modular abstract interpretation.
The framework separates a checking phase, which establishes the semantic content of the ghost instrumentation, from an exploitation phase that uses resource invariants and phase ghosts to guide validation.
The paper's authors are Schwarz, Ang, and Mathur, and the extended version targets POPL '27.

The claim complements the external proof admission in #160 and the proposed weak-memory litmus lane in #263.
The arXiv record publishes no checker artifact link, so the lab pins no checker and runs no witness validation.
A bounded check waits for public checker artifacts.
This note is related work only, and it adds no lane.

### relibc

Use `validate relibc` for concrete C-library comparisons on native Linux.
[relibc](https://github.com/redox-os/relibc) implements C and POSIX interfaces in Rust.
This optional validation command does not add a compiler lane or change `--lane all`.
Native targets are x86-64 Linux and AArch64 Linux.
Other hosts report `unsupported` before tool or sysroot access.

Build the pinned static sysroot on a matching Linux host:

```sh
nix build .#relibc --out-link .tools/relibc/sysroot
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab validate relibc \
  --sysroot .tools/relibc/sysroot --cases 4 --seed 1 --size 24 \
  --timeout-ms 120000 --max-storage-mib 1024 --min-free-mib 1024 \
  --out runs/relibc
```

The package uses the source, allocator, and Rust identities in [`pins.json`](../src/validation/relibc/pins.json).
It selects upstream Rust-libm mode.
Cargo source acquisition has a fixed hash for relibc and Rust library dependencies.
The library build uses offline Cargo sources and preserves the upstream lockfile.
The default development shell does not install or build relibc.
Setup needs free disk space for Rust, source acquisition, and native build products.

`--sysroot` selects the explicit library installation.
`--c-compiler` defaults to `cc` and selects the compiler for both library paths.
The Rust toolchain option does not replace the pinned relibc build toolchain.
Case count, size, and seed defaults and bounds match `run`.

At O0 and O2, host-libc and relibc programs must match explicit integer results.
Each generated case uses the same boundary and seeded inputs as the C lane.
The libc probe checks allocation, memory moves, strings, integer conversion, sorting, formatted output, and file operations.
The named false-expectation control must exit `86` with its exact diagnostic.
A compiler error, timeout, missing tool, or unrelated program failure cannot satisfy that control.

Candidate builds use `-nostdinc`, `-nostdlib`, and `-static` with explicit headers, startup objects, and `libc.a`.
Admission checks reject host headers, other C libraries, dynamic dependencies, and the wrong ELF architecture.
Reports retain source, expected output, compiler commands, process results, header dependencies, link maps, and binary hashes.
The sysroot manifest and all declared artifacts receive hash checks before and after execution.

The identity record describes declared build inputs and exact artifacts, not independent build attestation.
Static ELF, header, and link-map checks apply only to relibc candidates.
These checks do not establish universal libc correctness, complete POSIX coverage, or Redox behavior.
The generated C programs retain the [C implementation assumptions](architecture.md#c-compiler-assumptions).

For an installed CLI check on a configured Linux worker, use `checks.aarch64-linux.relibc` or `checks.x86_64-linux.relibc`.
The check includes lifecycle traces and the named rejection control.
An exported check alone does not establish successful execution.

### Relax

Use `validate relax` and `validate relax-live` for the optional [Makepad Relax](https://github.com/makepad/relax/tree/544158264603dbf90994ac47fc97a2636437b656) lanes.
Relax compiles and runs Rust source with its own front end, checker, and JIT.
These commands do not add a `run` lane, a Rust backend, or a compiler daemon.
They run on native x86-64 Linux only.
Other hosts report `unsupported` before tool access.

Relax is a library.
The `relax-host` package builds a small command host around the library's command driver.
[`pins.json`](../src/validation/relax/pins.json) pins the source revision, the source hash, the library provenance, and the bootstrap toolchain.
The host source and its lockfile are in [`nix/relax-host`](../nix/relax-host).
The project Rust toolchain builds the host, and that bootstrap compiler compiles no case.
The package manifest records the source, the host bytes and source, the bundled standard library tree, the library provenance, and the bootstrap compiler.

```sh
nix build .#relax-host --out-link .tools/relax/host
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab validate relax \
  --host .tools/relax/host/bin/compiler-lab-relax-host --cases 4 \
  --timeout-ms 120000 --out runs/relax
```

The `relax` development shell exports `COMPILER_LAB_RELAX_HOST` with the same executable.
Both commands check the manifest against the pins, hash the executable and the standard library tree, and compare the reported version with the pinned provenance.
A mismatch reports `unverified` before a case runs, and the check repeats after the run.
The package installs the Relax MIT license and the standard library credits under `share/licenses/compiler-lab-relax`.

#### Relax scalar comparisons

`validate relax` emits each generated scalar case as a single-file test and runs it with the host's `test` command.
Case count, size, and seed defaults and bounds match `run`.
The last input pair of each case is a fresh random nonce.
The program prints its backend, the nonce, and every output word.
The direct rustc reference compiles and runs the same file at `-Copt-level=0`.
The independent evaluator supplies every expected word, including the word for the nonce.

A Relax execution counts only with three observations.
The program reports Relax's standard library through `std::relax::domain`, which rustc's library lacks.
The program echoes this run's nonce.
The driver's summary reports the functions that it compiled, and the case test passed.
A version banner, a process identifier, or exit status `0` is not evidence.

`--profiles` selects the tier profiles to compare on identical inputs: `default`, `o3-off`, and `interpreter`.
`default` is Relax's baseline compilation with background O3 builds of hot code.
`o3-off` sets `MAKEPAD_RUN_O3=0`, and `interpreter` sets `MAKEPAD_RUN_NO_CODEGEN=1`.
Each run probes all three profiles once and reports each as `supported`, `unsupported`, or `unverified`.
The pinned host refuses `interpreter` on x86-64 Linux, so that profile reports `unsupported` there.
The driver reports compile totals, not the tier of each function.
Reports keep the requested tier, an `unobserved` tier, and the compile totals.
These profile names are not rustc optimization levels.

Each execution keeps an evidence key.
The key holds the source digest, the standard library tree digest, the host digest and provenance, the target and CPU, and the configuration.
Relax's disk cache stays off, so each run starts with cold private compiler state.
Reports name these boundaries: each case is one source file, no case links a native shim, and the disk cache is off.

Case outcomes are `pass`, `wrong_result`, `rejected`, `compiler_failure`, `execution_failure`, `malformed_output`, `timeout`, `storage_limit`, `unavailable`, `unsupported`, `unverified`, `stale`, and `reference_failure`.
Every run executes these controls:

| Control | Expected outcome |
| --- | --- |
| `missing-tool` | `unavailable` for an absent host |
| `native-substitution` | `unverified` for a substitute that reports the pinned version but runs the rustc build |
| `wrong-result` | `wrong_result` for a deliberately wrong emission |
| `failed-check` | `rejected` with E0308 in Relax and in rustc |
| `timeout` | `timeout` within a three-second deadline |
| `malformed-output` | `malformed_output` for an output line without a word |
| `stale-source`, `stale-std`, `stale-host`, `stale-target`, `stale-configuration` | `stale` for retained evidence with that one part changed |

`--replay` reads an earlier report directory, checks each retained case and source digest, and runs the retained subjects again.
Retained evidence with another key reads `stale`, and the new execution stands alone.
Equal keys must reproduce the retained outcome and outputs.
The lane has no reducer, so a failure reports reduction `unsupported` and keeps its complete subject.
Buffer cases and case contracts are unsupported features.

#### Relax live-update scenarios

`validate relax-live` runs Rust counterparts of scenarios from Noble's live-update corpus.
`--corpus` names Noble's `verification/live-update-corpus/evidence/corpus.json` with schema `noble-live-update-corpus/v1`.
The command binds the corpus digest, revision, source commit, Noble profile identity, and each scenario's digest.

```sh
nix develop --command ./target/debug/compiler-lab validate relax-live \
  --host .tools/relax/host/bin/compiler-lab-relax-host \
  --corpus ../noble-lang/verification/live-update-corpus/evidence/corpus.json \
  --timeout-ms 120000 --out runs/relax-live
```

| Scenario | Noble case | Versions |
| --- | --- | --- |
| `held-root-and-new-root` | `held-root-and-new-root` | A root parked across an edit, a new root, and a transitive chain |
| `saved-callables-and-retention` | `saved-program-and-package-retention` | A stored closure and a stored fn pointer across three edits |
| `effect-prefix-and-rollback` | `relocation-and-effect-prefix` | Effects before a panic, rollback of the patch group, and a later edit |
| `typed-admission` | `typed-cases-and-bounds` | Type, signature, layout, and borrow errors, then a corrected edit |

The fixtures are in [`src/validation/relax_live`](../src/validation/relax_live).
A frozen [Relax profile](../src/validation/relax_live/profile.json) declares eight dimensions.
They are the version-selection boundary, active frames, saved callables, update-group atomicity, incompatible layouts, reclamation, admission, and abnormal exit.
The profile cites upstream files with their digests, and each run checks those digests against the pinned source.
Noble's `ownership-duplicates-and-modules` scenario reports `unsupported` without a run, because Relax has no per-value owner.

For each scenario, the command compiles and runs every version with rustc and loads it fresh with the Relax test driver.
Then one `live` session applies the versions in order to one process.
The driver runs the test twice before the first edit and once after each edit or rollback.
Each run prints a session token, a process image word, the process identifier, memory samples, and the scenario's values.
Every value names the code version that produced it.

Reports retain the raw streams with digests, the exact edits and their order, each edit's outcome, the selected versions, and the normal and abnormal effect prefixes.
Each declared expectation names its origin: the fixture arithmetic, the frozen profile, or the rustc reference.
The Relax contract class uses only the Relax profile.
A separate relation compares each dimension that Noble's scenario anticipates: `intentional-semantic-difference`, `correspondence`, or `unsupported`.
Result classes follow Noble's corpus: `contract-violation`, `intentional-semantic-difference`, `supported-outcome`, `unexpected-refusal`, `runtime-failure`, `unsupported`, and `not-run`.
Timing and memory samples bind the scenario, the Relax revision, the host and profile digests, the edit binding, the class, and each edit's outcome.
`noble_columns` holds one Relax column for each Noble case, shaped after the corpus's `other_runtime` entry.
Each column names its record files and their digests, and the first `--admission` setting gives its top-level class.

`typed-admission` runs once for each `--admission` setting, `default` and `check-first`.
`check-first` sets Relax's `jit::CHECK_FIRST` through the host.
Each run evaluates the checked-before-execution policy of [issue 189](https://github.com/brittonr/compiler-lab/issues/189).
A version that the pinned rustc rejects must not run after its edit.
Fresh loads and live edits both keep observations.
The report lists each policy outcome in `temporal_admission`.
A policy failure is a retained observation of that Relax setting, and it does not change the command outcome.

Every run verifies its retained evidence again, then checks five mutated copies.
The mutations are a wrong held-root version, a changed raw stream, a trapping saved closure, a changed edit digest, and a changed profile.
Each copy must fail for its intended reason.
`--replay` verifies an earlier report directory, applies its retained edits again, and compares edit outcomes, selected versions, effect prefixes, and classes.
A changed host, provenance, or standard library reads `stale`.

These results do not promote a canonical Noble case or claim model-to-implementation correspondence.
They do not require Relax to implement Noble's root-pinned selection.

## Finite protocols

### hardware

Use `validate hardware` to check one versioned hardware contract and one supplied evidence receipt.
`inventory.json` names every fixture with its decision, and a test compares the table with the directory.
The command does not run a simulator, solver, checker, or device.
Every report states this trust boundary.
A refused receipt joins its reasons as separate sentences, and an absent claim reads so.

```sh
./target/debug/compiler-lab validate hardware \
  --manifest src/validation/hardware/fixtures/combinational.manifest.json \
  --receipt src/validation/hardware/fixtures/combinational.receipt.json \
  --out runs/hardware
```

The manifest declares one profile, one contract, one reference trust boundary, and one source closure.
The initial profiles are `combinational-bitvector-v1` and `i32-tensor-device-v1`.
The first profile limits widths to 8, 16, 32, or 64 bits.
A width outside that set reports `unsupported` before evidence admission.

The receipt binds the caller-supplied bytes of the artifacts, contract, parameters, profile, provider, required assertions, and source closure.
The required assertion collection enters the binding in canonical order by identity.
Each entry keeps only its identity, location, and statement.
A repeated, absent, or blank assertion field refuses the binding.
The binding excludes candidate provenance.
A changed contract, parameter, artifact, provider, assertion, or source closure invalidates evidence reuse.
The consumer `examples/hardware.py` recomputes the same digest from the standard library only.

The frozen binding is version 3.
A receipt names the binding version in its subject.
A receipt that names an earlier or absent version always fails admission.
An earlier receipt stays inspectable, but a profile relabel never admits it.

The contract acceptance also declares the expected inventory.
The inventory names one strategy, the expected partition set of each claim, and the property identity of each assertion.
The caller declares that inventory before candidate execution.
Admission needs each expected partition exactly once.
A missing, repeated, unexpected, or substituted partition fails admission.
A failed, timeout, unchecked, or unknown partition fails its claim.
An optional partition can accompany the expected set but never replace it.
A provider completion marker cannot replace an expected result.
A manifest without an inventory stays inspectable, but it never admits evidence.
A declared alternative strategy admits only the evidence that binds its own inventory.

Inspection and admission are different results.
A manifest alone reports `unverified` with state `inspection_only`.
A receipt adds one admission decision.
A historical success marker always fails admission.
The `--require-fresh` option also rejects a marker that is not fresh.

Admission requires one passing partition for every required claim.
A timeout, failure, or missing partition cannot satisfy a required claim.
A receipt claim outside the contract stays unused, and admission names it.
A bounded claim must reach the policy minimum depth.
A required coverage policy rejects every omitted assertion at its stated location.
Each coverage entry also states the frozen statement that it covers.
A changed statement fails coverage even when the identity and imported property match.

Device evidence must name its firmware, runtime, initial-data identity, decoder, and device observation.
A supplied device identity is never remote attestation.
The command rejects a receipt that claims an attested device identity.

Exact integers above 2^53 keep their decimal value in a receipt and in every report.

### Sequential protocol checks

The `rtl-protocol` command checks one versioned transition contract against retained RTL and a formal harness.
The initial profiles are `ready-valid-v1` and `fifo-v1`.
Each profile admits one positive-edge clock, a synchronous reset, and a fixed data width.
The FIFO profile admits capacities from one through eight entries.

```sh
./target/debug/compiler-lab validate rtl-protocol \
  --contract src/validation/rtl_protocol/fixtures/ready-valid.contract.json \
  --rtl src/validation/rtl_protocol/fixtures/ready-valid.rtl.v \
  --harness src/validation/rtl_protocol/fixtures/ready-valid.formal.v \
  --out runs/rtl-protocol
```

The contract owns the environment assumptions, the reset epoch, the safety properties, and the required covers.
A contract that declares no safety property or no cover is an invalid input.
An RTL protocol contract refusal names both values.
A retained protocol request refusal names both values.
A retained digest or bound refusal names both values.
A pinned solver mismatch names both identities.
It declares harness parameters, and each result binds them.
It also names each harness monitor that starts at zero.
The candidate registers keep an arbitrary initial value, and the reset asserts at cycle one.

A pinned Yosys SAT engine checks each safety property and each cover at the requested bound.
The requested bound cannot exceed the declared bound.
A failed admission joins its reasons as separate sentences.
A shallow pass reports its checked bound, and it never implies the declared bound.
A bounded success stays bounded, and an unbounded or induction requirement reports `unsupported`.
A progress property stays `unproved` and states its fairness assumption.
A failed property or an unreached cover fails admission.

The Yosys engine here also carries the native SAT and temporal-induction modes.
A probe of `-tempinduct` on the present `ready-valid` monitor fails its base case.
The finite-width `pushed` and `popped` counters do not hold from an arbitrary initial state.
An unbounded route first needs a sound ghost abstraction, which is [#131](https://github.com/brittonr/compiler-lab/issues/131).

The solver retains input and output values with each counterexample and reached-cover witness.
Each `covers[].witness` record names its WaveJSON file and retained digest.
A refused cover keeps its outcome and omits the witness record.
Yosys writes a bare backslash in a signal name, so the lane doubles it and the trace reads as JSON.
The report marks that normalization on each retained model record.
Replay reads the retained request and refuses changed RTL, harness, contract, or solver bytes.

The retained `defect-matrix.json` links each negative control to its obligation and evidence kind.
A later handoff defect stays hidden below its observable bound.
The corrected companion holds the same obligations at the small and large initialization configurations.

### Process networks

```sh
./target/debug/compiler-lab validate process-net --out runs/validation-process-net
```

The first profile has two deterministic processes and two ordered channels.
Each process sends two tokens, then receives two.
The command runs the unbounded reference, capacity one, and capacity two.
It compiles each program into the `process-net-rules-v1` vocabulary.

The reference and the net engine explore the same finite state space.
The unbounded and capacity-two runs must complete with equal ordered outputs and events.
The capacity-one run must deadlock at phases 1 and 1, with one token in each channel.
The report retains the program, the net, the deadlock state, and the event trace.

Controls cover swapped FIFO order, a dropped token, a duplicated token, an off-by-one capacity, a premature completion, and a spurious wakeup.
The distinct and repeated payload cases both run.
`--replay` verifies the retained program and net identities and reproduces the observations.
A state limit reports `unsupported`.
A changed net fails the replay.

The report records construction, search, readback, and total phase timing.
It records explored states, transitions, send and receive counts, and the queue high-water mark.
Search rates appear only for completed matched workloads.
A continuation decision records whether more finite streaming fixtures are justified.

The profile covers one finite fixture.
It is not a general process-to-net translation proof or a concurrency proof.
A deadlock witness covers the declared bounds only.

### Pinned Fursoy FIFO qualification

The [FIFO fixture](../extensions/fursoy_fifo/manifest.json) retains Fursoy revision `e0233f43dd5f44252859173e818066654d649c8f` and its Apache license.
It checks 8-bit words at separate depths 1, 2, and 3 through the existing `rtl-protocol` route.
Each profile uses one positive-edge clock and synchronous active-high reset and flush.
Reset and flush suppress transfers and discard queued items at the positive edge.
A full queue can accept input when the consumer is ready, including simultaneous replacement.

```sh
cargo build --locked --bin compiler-lab
python3 extensions/fursoy_fifo/qualify.py --out runs/fursoy-fifo
```

The runner needs Python, sv2v, Yosys, Verilator, a C++ compiler, and GNU Make.
The project shell supplies the pinned tools.
Conversion, native build, simulation, and individual solver commands each use a default deadline of 120 seconds.
Each output path must be new.

An independent item-list oracle checks both sides of every concrete positive edge.
The six corpus traces cover empty behavior, full replacement, wraparound, repeated stalls, reset while nonempty, and flush while nonempty.
A separate queue monitor checks public handshakes, occupancy, ordering, conservation, stalled data, reset and flush, full replacement, and empty output.
The candidate state starts arbitrary in the formal check, and reset asserts at the first step.
Later inputs remain unconstrained two-state values.

Each formal profile declares a bound of 16 steps.
Nine reachability covers establish a satisfiable reset environment and the named transition scenarios within that bound.
The report retains concrete models for rejected properties and reached covers.
Every model enters the original SystemVerilog simulation with the same inputs and initial memory.

Yosys can remove unobserved storage from a model.
Replay sets those unconstrained memory words to zero and records that choice.
Every public output must still match the solver model at every retained step.
The independent queue oracle also checks the resulting raw trace.
The source's own assertions remain active.

Pointer, count, order, stalled-data, and flush controls must reject their named safety property.
The pointer and order controls remain equivalent at depth one, where both pointer choices name the same slot.
The report preserves those passing cases instead of inventing defects.
The original FIFO is a positive control, not an asserted upstream defect.

The retained inputs include the source, license, corpus, mutation definitions, contracts, formal monitor, testbench, Python checker, common helper, and exact checker binary.
Replay does not need the original fixture directory or original compiler-lab executable:

```sh
python3 runs/fursoy-fifo/inputs/qualify.py --out runs/fursoy-fifo-replay
```

A top-level `pass` means that the bounded controls match their declared outcomes.
Inspect each candidate's `bounded_safety`, `sample_outcome`, `witness_replay`, and exact checked bound.
Shallow, unsupported, or incomplete evidence cannot establish this qualification.
The profile does not establish other widths or depths, whole-core correctness, induction, fairness, or eventual delivery.
Issues [#131](https://github.com/brittonr/compiler-lab/issues/131) and [#132](https://github.com/brittonr/compiler-lab/issues/132) retain those separate proof goals.

### Combinational RTL admission

The `rtl-equivalence` command admits external combinational RTL against two fixed signed-shift contracts.
Both contracts read 64-bit `x` and `y` inputs and write a 64-bit `out`.
The default `signed-scale` contract shifts signed 64-bit `x` right by `y[5:0]`.
The `signed-scale-word` contract shifts signed `x[31:0]` right by `y[4:0]` and extends the result sign to 64 bits.
Each separate contract covers all 2^128 two-state input valuations without a precondition.

A shared `NAME=VALUE` parameter reaches Icarus as a `defparam` and Yosys as `chparam -set`, so the proof and the simulation use one configuration.
A replay reuses the parameters that the recorded request holds.
A repeated parameter name refuses before any tool runs.
The reference is a Rust bit-vector right shift in the command.

`--module NAME` selects the top in both source simulation and synthesized-netlist simulation.
The default is `signed_scale`.
A neighbouring `signed_scale` module cannot replace the selected top.
Replay uses the selected module with the retained parameter configuration.
Pass the same `--module` value when replay names a nondefault top.
Pass `--contract signed-scale-word` when replay uses that contract.

The parameter delimiter `#` can directly follow the module name, as in `module signed_scale#(...)`.
Both RTL lanes accept this compact header in declaration and port checks.
A longer identifier still cannot replace the selected module name.

Both module readers accept ASCII whitespace between the module keyword and name, and after the name.
Tabs, line breaks, and CRLF headers retain their exact source bytes.
The keyword and module name still need complete identifier boundaries.
A form feed or bare carriage return can pass these source checks, but Yosys can reject its syntax.

The module-boundary reader skips line and block comments.
`module` and `endmodule` match complete source tokens, not substrings inside identifiers, strings, or escaped identifiers.
Quoted escapes stay inside their string token.
Comments can separate the module keyword, name, and port or parameter list.
These checks do not preprocess source or replace either compiler's syntax checks.

The declaration and body readers compare logical module names.
A backslash escape prefix does not change a simple module name.
Thus, `signed_scale` and `\signed_scale` select the same top.
The request keeps its supplied spelling, and retained source bytes do not change.
Replay applies the same name check.

Both simulation lanes connect the fixed `x`, `y`, and `out` ports by name.
The selected top can declare these ports in any order.
The interface check still enforces each port's name, direction, and 64-bit width.
The same rule applies to retained replay and synthesized netlists.

The port reader uses source tokens for directions, names, and literal decimal range bounds.
Comments and strings cannot supply declarations or change an inherited width.
Local function and task ports do not count as module ports.
Initializer references do not declare ports.

Decimal bounds accept underscore separators after their first digit.
`[6_3:0_0]`, `[6__3:0_]`, and `[0_0:6_3]` each describe a 64-bit range.
The reader preserves source bytes and replay bindings.
An initial underscore names an identifier, not a numeric literal.
Checked decimal accumulation still refuses magnitudes above `u64::MAX`.

Each decimal bound can start with one `+` or `-` sign.
`[31:-32]`, `[-1:-64]`, and `[+63:+0]` each describe a 64-bit range.
The reader treats `-0` as zero.
Opposite signs use a checked sum of magnitudes before the final width increment.
Repeated signs and symbolic bounds remain unsupported.

The width of a packed port is the product of all its literal packed dimensions.
A total width of 64 bits can proceed to simulation and equivalence checks.
An unpacked dimension after a port name is outside the scalar contract.
Both RTL commands report unpacked arrays as `unsupported` at the interface stage, including retained replay.

Range bounds and packed width products keep their overflow checks.
An explicit range with invalid bounds cannot inherit an earlier port width.
Both RTL commands report these cases as `unsupported` at the interface stage, including retained replay.
The refusal names an unsupported declaration, not an absent port name.
General range expressions and user-defined type widths remain outside these source checks.

Each replay output retains the domain request and exact copies of the reference and candidate sources.
The output can serve as the next replay input without the original run directory.
Synthesis replay outputs also support `rtl-comparison`.
Source names, digests, parameter values, and the source binding stay unchanged.

Each candidate closure passes four stages.
The identity stage refuses a candidate closure whose digests match the reference closure.
It also refuses a candidate closure that repeats an earlier candidate.
Such a candidate proves nothing, so the report names it `unsupported`.
The interface stage reads every port declaration and needs one 64-bit `x`, one 64-bit `y`, and one 64-bit `out`.
Both the ANSI header and separate `input`/`output` lines count.
Only the top module body answers, so a neighbouring module cannot speak for it.
A commented `endmodule` does not end the body, so a note in the file cannot hide a port.
A port range counts its bits in either order, so `[0:63]` and `[63:0]` both read as 64 bits.
A port that follows a comma inherits the range of the name before it.
A narrower or wider port reports `unsupported` with its width, so a port mistake never reads as a behavioural counterexample.

The first behavioural stage compares 64 boundary input pairs with the Rust reference through Icarus and `vvp`.
A candidate that Icarus cannot build reports at its own `build` stage.
The second stage checks every input valuation with a controlled Yosys output-equality miter.
A valid numeric simulation mismatch still reaches this separate solver stage.
Build, execution, and malformed-output errors stop before the miter.

Yosys flattens the reference and candidate, creates the miter, and proves its mismatch output stays zero.
The miter removes imported formal constraints, so candidate assertions and assumptions cannot weaken the frozen equality obligation.
A process exit alone does not establish a proof.
An absent proof result stays `unverified`, and a failed tool command stays separate from a counterexample.

A rejected miter retains its complete defined input words and both result words in `counterexample-N.json`.
The checker then builds and executes a fresh one-input Icarus testbench against the same retained candidate.
The `witnesses` array records the input, expected result, formal result, concrete result, and replay outcome.
Only the same reproduced numeric violation establishes the concrete counterexample.

A shared parameter needs one nonempty name and one nonempty value in `NAME=VALUE` form.
A malformed parameter stops at exit 2 and names the entry.
A replay contract or module refusal names both values.
An expected binding refusal names both digests.
A parameter with a control character is refused and shown escaped.
A reset polarity or timing refusal names the value.
A clock, reset state, or width refusal names the value.
A synthesis bundle refusal names the path and the value.
An incomparable key refusal names the bundle and both digests.
A retained receipt refusal names both digests.
A replay case or configuration refusal names its path.
A reduction names an unsupported report schema.
A semantic replay refusal names the schema or both digests.
A witness record refusal names the differing entry.
A search comparison names the differing witness.
A search comparison names the seed, counts, and coverage.
A search refusal names the profile, program, or termination.
A search refusal names the evaluator, candidate, and strategies.
A search refusal names the targets, counts, and evidence.
A source-fuzz refusal names its schema.
A build-system release refusal names both releases.
A build-system host refusal names both targets.
A tensor element or overflow refusal names the value.
An empty partition identity names its claim.
An empty imported property names its assertion.
An empty protocol property names its index.
An empty monitor, cover, or initial policy names its value.
An empty clock or reset name names its field.
An empty cover signal stops at exit 2.
An empty snapshot path names its corpus project.
A failed case detail names its first failing backend.
A stopped model case names its case and outcome.
A guided stop names its case counts.
An over-size fuzz source names its path, size, and limit.
An ELF inventory refusal names the locator, digest, scope, or query.
An ELF limit refusal names the held value and its bound.
An ELF schema, profile, or binding refusal names its value.
An empty or long source bundle reference names its input.
A pair triple or layout reason names the declared value.
An unreadable pair external reads as two sentences and names the byte.
A failed artifact outcome reads as its own sentence.
A timed-out Terrane run names the timeout without the absent-evidence label.
A Kani refusal reads as two sentences.
A silent debugger stop says it captured no message.
An absent WasmCert closure reports before a case limit.
An ELF input read names its path with the standard wording.
An absent lab manifest reads as its own sentence.
An existing output path reads as a path, not a directory.
An unusable output parent names its path.
A conformance pass names its fixtures before the verb.
A target observation keeps its stage in the record, not the detail.
A stopped isolation probe names itself and its outcome.
A guided storage stop reads as the session sentence.
A bad benchmark size names its value.
A corpus tool error keeps its mapped outcome.
A blocked MIR resolution keeps its own outcome.
A missing retained search names its path.
A missing pair replay file names the file itself.
A missing certificate replay file names the file.
A missing replay qualification report takes the house form.
A missing fuzz trial names the trial file.
A missing retained file takes the cannot-resolve form.
A parameter value with a second equals sign stops at the parser.
A synthesis detail keeps its candidate and stage in the record.
A silent Yosys stop names its status.
A failing benchmark row stands apart from its cause.
A benchmark failure line names its outcome and cause.
A bad protocol contract takes the cannot-parse wording.
A pair request read or parse takes the same wording.
A missing pilot producer file takes the same wording.
A build-system cause keeps its adapter in the record.
An ELF fact cause reads without a kind label.
An invalid ELF input reports a harness error.
A failed self-probe reads as a sentence.
An exhausted receipt bound names its limit.
An over-count inventory names both numbers.
A repeated query names its id.
A MIR capture cause drops the compiler tag.
A snapshot source read takes the house form.
A snapshot diff read takes the same form.
A churn version refusal names its side and value.
A churn corpus read takes the house form.
A silent Charon stop names its status.
A missing LLBC output names its path.
A missing Verus version names its side.
A silent Verus front end names its status.
A missing VIR directory takes the house form.
A VIR file without functions names its path.
A Vermilion refusal names its checkout.
A missing runner tool reads as two sentences.
A manifest read failure names the read.
A wrong obligation schema names its value.
A missing checker artifact takes the house form.
A missing Lake packages link names its path.
A missing obligations import names its path.
A file identity read takes the house form.
A storage stop reads as one sentence at the terminal and in the report.
A present tool detail reads as a sentence.
A dataset deduplication note reads as a sentence.
A lifecycle case detail names its event and stops.
A revisions timer scope reads as a sentence.
A coverage scope reads as a sentence.
A dataset record names its language and assembly format.
A synthesis measurement source reads as a sentence.
A readelf pin refusal names the observed version.
An unusable readelf observation reads as a clause.
A stopped ELF input names its locator.
A tool absence detail reads as a clause.
An unsupported reduction names the observations that stay unsupported.
A refused native command names its subject and its exit code.
A native candidate mismatch reads as a sentence.
An ABI stop names the input and the state.
A refused native command detail keeps one cause line.
A snapshot directory names the snapshot file inside it.
A snapshot source directory names its refusal.
A churn report without its binaries names them in a detail.
An existing output path reads as one sentence.
An unsupported regression refusal names the saved observations.
A provenance tool refusal reads as one sentence.
An absent spec source names its path.
A hardware record that does not decode names its path.
A replay digest mismatch names both sides.
A missing retained receipt names its path.
A benchmark probe names its status word.
A chicken dry-run line reads as a sentence.
A missing program refusal drops the OS tail.
A feedback flag without a comparison export is a caller error.
An absent candidate input names its path without an OS tail.
An absent dataset case names its path without an OS tail.
An absent revision sequence names its path without an OS tail.
An absent oracle root names its path without an OS tail.
An absent regression source names its path without an OS tail.
An absent proof setup names its path without an OS tail.
An absent repair manifest names its path without an OS tail.
A bundle without its config names the file without an OS tail.
A reduction bundle without its report does the same.
A reduction bundle without its case does the same.
An absent native proof closure names its path.
An incomplete retained receipt names the condition that failed.
An altered retained header names the field and both values.
A retained report that does not decode names its path.
A raw producer observation that does not decode names its receipt.
A replay case that does not decode names its path.
The validate summary names the work that its subcommands do.
A program that the host cannot execute names the remedy.
A dataset case that fails validation names its file.
A capability export keeps its output path new.
A capability export creates its parent directories.
A coverage gap reads as its own sentence.
A hardware pass names its claim count and contract.
An absent Sail proof library names its path without an OS tail.
An absent Verus root names its path without an OS tail.
A retained file refusal names its path without an OS tail.
A pinned binary refusal names its path without an OS tail.
A RISC-V capture refusal names its path in every form.
A source corpus manifest refusal names its path in every form.
An absent source-fuzz bundle names its path without an OS tail.
An absent build-system setup names its path and its setup script.
An unusable output directory names its path.
A file as the output parent reads as its own sentence.
A comparison replay accepts the feedback flag.
A comparison record that does not decode names its path.
A compiletest setting names itself and the current mode.
A missing compiletest input names its flag.
A wrong Rust commit identity names what it holds.
An absent Rust checkout names its path without an OS tail.
An absent retained request names its path without an OS tail.
An absent pair module names its role and path.
An absent retained binding names its path.
An absent ELF input names its path without an OS tail.
An ELF inventory that does not decode names its path.
An ELF inventory that fails validation names its path.
A benchmark baseline is read before the measurement.
An absent tool at an explicit path names the path once.
An absent tool detail names an explicit path.
A missing input reads as absent, not as a failed existence test.
A reduction schema that does not decode names its file.
An absent qualification report names its path.
A blocked Lean stage names its cause before the claim limit.
A single corpus pass names its project.
A corpus manifest refusal names its path in every form.
A conformance detail prints a fixture name as the CLI spells it.
An empty MIR capture names its source.
An unsupported snapshot schema names its file.
A snapshot diff omits the zero counts.
A churn version refusal quotes the version text.
A producer tool path names the producer it needs.
A producer option flag names its producer too.
A non-default VIR stage needs the Verus producer.
A checked CLIF profile names its flag and needs a CLIF lane.
A MIR refusal names its source.
A daemon conformance report names its first failing fixture.
A daemon run that only skips documented work stays unverified.
A non-default daemon codegen needs daemon mode.
An absent daemon tool directory names its path.
An absent daemon tool names itself and its path.
A daemon fail names the cause when the record holds none.
An unsupported daemon run names its contract gap.
An unavailable codegen backend names the file it lacks.
An equivalence detail keeps its stage in the record.
A blocked translation lane reads as two sentences.
The report keeps boundary simulation, equivalence, and witness replay observations separate.

Repeat `--candidate` for independent implementations.
Use `--reference-include` and `--candidate-include` for source files that the top module reads.
The request binds the roles, names, and file digests of every source file, the module, the contract, and shared parameters.
Supply `--expect-binding-sha256` to refuse a changed closure, a substituted reference, or a changed parameter set.
Supply `--replay <RETAINED>` to rerun the retained source copies and their binding.

The RTL replay lanes resolve retained requests and source files under the canonical bundle root.
Only normal relative path components are valid.
A symbolic link may name another file inside the bundle, but not an external file.
These path checks do not provide an OS sandbox or prevent concurrent file changes.

Both RTL replay lanes accept retained request schema `1` only.
Other versions cause exit `2` before source checks or tool execution.
A matching request digest does not make an unsupported schema valid.

Both RTL replay lanes need at least one retained reference source entry.
An empty `reference` inventory causes exit `2` before tool execution, even when its digest matches.
Files that remain in the bundle do not replace missing inventory entries.

Each `reference` source entry uses role `reference`.
Each `candidate` entry uses `candidateN`, where `N` contains one or more ASCII decimal digits.
The source role names a directory, not an implementation ID.
A role must agree with its inventory.
An invalid role causes exit `2` before tools, even when the file digest and request binding match.

Use `--yosys`, `--iverilog`, and `--vvp` to name each engine.
A missing engine produces `unavailable`.

A pass is a solver-backed combinational claim with an explicit trust boundary.
It is not a Lean or HOL kernel proof.
It does not establish natural-language intent, the Rust reference implementation, or native-code correctness.
The two contracts keep SRA and SRAW as separate obligations.

### SystemVerilog proposal into RTL admission

The optional [ast-grep HDL pilot](../validation/ast_grep_hdl/manifest.json) pins the `gmlarumbe/tree-sitter-systemverilog` grammar at `ad3921ba232ba50cf95935bf07554b63b39a1e39`, ast-grep 0.51.3, and one full-assignment rule.
The runner builds the native parser, rewrites `y[5:0]` to `(y & 6'h3f)`, and sends the candidate through the existing simulation and Yosys equivalence lane.
The [receipt](../validation/ast_grep_hdl/receipt.json) records the grammar, engine, rule, reference, candidate, and tool identities.
The candidate passes 64 boundary simulations and all-input Yosys equivalence.
A logical-shift control and a wrong-mask control fail simulation and the miter, and the witness replay reproduces each counterexample.
A candidate that differs only at `x = 2` passes all 64 boundary simulations and fails the all-input Yosys check.
An X-valued output reports `harness_error` before the miter.
An unchanged replacement is refused before the RTL lane.
The fixture set records one match for the positive, formatting, and comment/string cases.
It records two matches for the ambiguous case and none for the malformed, truncated, and out-of-profile cases.
A header edit and an unregistered Futhark, Lean, or Verus rule are rejected.
The pilot covers one module and one rule.
It does not validate the grammar beyond the fixture or claim proof about ast-grep.

### Pinned Fursoy Zbb corpus

The [Fursoy fixture](../extensions/fursoy_zbb/manifest.json) checks encoded instructions through the original two-channel decoder and two ALU instances.
It does not inject decoded operations.
The source closure pins Fursoy revision `e0233f43dd5f44252859173e818066654d649c8f` and retains its Apache license.
The independent encoding contract pins riscv-opcodes revision `f24ac23ec9fa947011781a09cd6fd25a7c36dc45` and retains its BSD license.
The contract covers RV64 `MIN`, `MINU`, `MAX`, `MAXU`, `CLZ`, `CTZ`, and `CPOP`.

```sh
python3 extensions/fursoy_zbb/qualify.py --out runs/fursoy-zbb
```

The runner needs Python, Verilator, a C++ compiler, and GNU Make on `PATH`.
The corpus contains canonical words, adjacent illegal encodings, different register fields, and sign-sensitive operands.
Both channels receive different entries under independent and simultaneous validity masks.
The inputs enter at the fetch-entry boundary, not through fetched program execution.
The illegal controls apply only to the declared RV64I plus Zbb profile.

The corrected companion changes the three count-operation prefixes and the `MINU`/`MAX` decoder mappings.
Separate mutations restore each defect.
The original source stays unchanged.
The report retains every expected field, actual decode field, execution result, and mismatch.
It also retains exact source variants, licenses, commands, outputs, executable digests, and checker identities.

A top-level `pass` means that the finite regression controls match their declared outcomes.
The corrected candidate reports `sample_outcome: pass` and `outcome: unverified`.
Sample agreement is not formal equivalence or whole-CPU ISA conformance.
Missing tools, unsupported elaboration, tool errors, and timeouts remain separate outcomes.
The default deadline is 120 seconds per command.

The output contains a complete checker and source snapshot.
Replay does not need the original fixture directory:

```sh
python3 runs/fursoy-zbb/inputs/qualify.py --out runs/fursoy-zbb-replay
```

### Pinned Fursoy trap corpus

The [trap fixture](../extensions/fursoy_traps/manifest.json) checks the pinned Fursoy CSR module and decoder.
The source closure retains revision `e0233f43dd5f44252859173e818066654d649c8f` and its Apache license.
The independent contract retains privileged-ISA revision `5f1104a0613af80219232b1e4bc108f9ec2bd6b2`, its source anchors, and its CC-BY license.
Candidate RTL does not define the expected trap state.

```sh
python3 extensions/fursoy_traps/qualify.py --out runs/fursoy-traps
```

The runner needs Python, Verilator, a C++ compiler, and GNU Make on `PATH`.
The finite corpus contains 90 cases with direct and vectored machine and supervisor traps.
Illegal instructions, breakpoints, and ECALLs enter through the decoder as encoded words.
CSR setup uses decoded CSRRW issue and retirement, with MRET for supervisor and user origins.
The test-only CSR injection port stays disabled.
Interrupt controls use the software, timer, machine external, and supervisor external pins.

Each case declares PC, vectors, status, delegation, local enables, and pending pins.
The contract checks target PC, saved PC, cause, interrupt bit, privilege, TVAL, status changes, redirect, and flush.
Synchronous exceptions always select BASE, even in vectored mode.
Enabled vectored interrupts select BASE plus four times the cause.
Disabled or lower-privilege interrupts preserve the architectural state.
The selected profile uses zero TVAL for these exceptions.

The original source fails the synchronous vectored cases.
The corrected companion removes only the two synchronous offsets.
One mutation restores those offsets, and another removes interrupt offsets.
Both mutations must fail their corresponding independent checks.
The report retains every setup clock, before state, event state, mismatch, source variant, command, tool identity, and executable digest.
Decoder exception observations use the pre-edge sample, and architectural CSR fields use the post-edge state.

Each case contains one event and at most 96 clocks.
The profile excludes nested traps, concurrent interrupt priority, return-after-trap sequences, and optional trap extensions.
The adapter injects instruction and retirement inputs, not fetched programs.
Fetched execution reports `unsupported`.
The default deadline is 120 seconds per command.
Missing tools, unsupported elaboration, tool errors, and timeouts remain separate outcomes.

A top-level `pass` means that the finite controls match their declared outcomes.
The corrected candidate reports `sample_outcome: pass` and `outcome: unverified`.
Sample agreement does not prove formal equivalence or whole-core correctness.
No induction or eventual-delivery proof runs in this profile.

The retained snapshot includes the common Fursoy process helper, checker, corpus, specification, licenses, and candidate sources.
Replay does not need the original fixture directory:

```sh
python3 runs/fursoy-traps/inputs/qualify.py --out runs/fursoy-traps-replay
```

### Pinned Fursoy SRA and SRAW qualification

The [ALU fixture](../extensions/fursoy_sra/manifest.json) qualifies the original Fursoy Slice-1 ALU through the existing RTL route.
It retains the package, ALU, and Apache license at revision `e0233f43dd5f44252859173e818066654d649c8f`.
Separate fixed adapters select `ALU_SRA` and `ALU_SRAW`.
The adapters contain no parameters or candidate preconditions.
The independent Python oracle and reference RTL use mathematical signed-shift rules, not the candidate barrel-shifter stages.

```sh
python3 extensions/fursoy_sra/qualify.py --out runs/fursoy-sra
```

Build `target/debug/compiler-lab` first, or supply its path with `--compiler-lab`.
The project shell supplies pinned sv2v, Yosys, Icarus, and Verilator.
The runner also needs Python, a C++ compiler, GNU Make, and `vvp` on `PATH`.
The default deadline is 120 seconds per command.

The 256-case finite corpus covers zero shifts, negative operands, every low count pattern, high count bits, and shifts 31, 32, and 63.
SRAW checks also preserve low-word sign and independence from unrelated high operand bits.
Verilator executes the original SystemVerilog closure, not a substitute shift implementation.
Pinned sv2v converts each complete package, ALU, and adapter closure for the existing RTL command.
The controlled miter proves each separate 2^128-input obligation against its own frozen reference.

Four source mutations test logical fill, wrong sign fill, zero word extension, and incorrect count masks.
Each mutation declares its separate SRA and SRAW outcomes.
Every formal counterexample also enters a fresh raw-SystemVerilog simulation.
The report checks the same input and the same violating result across Yosys, Icarus, Verilator, and the independent oracle.
Finite agreement without the complete equivalence observation cannot satisfy this profile.

The report binds the original source, companion source, adapter, converted Verilog, mathematical references, corpus, checker inputs, and tool identities.
It retains commands, outputs, executable digests, solver witnesses, native samples, and per-operation bindings.
Missing tools, unsupported conversion or elaboration, command failures, timeouts, and incomplete proofs remain distinct outcomes.
The original ALU is the positive control, not an asserted defect.

The output retains the Python checker, common helper, source closure, and exact compiler-lab checker binary.
Replay does not need the original fixture directory or original checker executable:

```sh
python3 runs/fursoy-sra/inputs/qualify.py --out runs/fursoy-sra-replay
```

The trust boundary includes sv2v conversion, the mathematical references, simulators, Yosys, and the retained checker binary.
This fixture does not prove decoder correctness, other ALU operations, whole-core correctness, or a Lean or HOL theorem.

### Bounded integer matrix schedules

The [CPU fixture](../extensions/integer_matmul/corpus.json) checks a separate wrapping-u32 matrix contract.
It does not expand the scalar `llvm-pair` profile.
For each logical output, it computes the complete dot product modulo 2^32.
The independent Python oracle uses wide products and sums before reduction.

```sh
python3 extensions/integer_matmul/qualify.py --out runs/integer-matmul
```

The command needs Python 3 and a C11 compiler on `PATH`.
The default compiler is `clang`.
Use `--cc` to select a different compiler explicitly.
All variants use `-O2 -std=c11`, one thread, and the same frozen inputs.
The initial host profile needs little-endian POSIX execution.

The corpus contains nine rectangular or boundary shapes, including six held-out shapes.
Logical dimensions range from one through sixteen.
Each row stride ranges from its logical width through 64 words.
Zero dimensions and aliased inputs report `unsupported`.
The input arrays cannot overlap the output, and output row padding must remain unchanged.
Input words include zero, signed-boundary bit patterns, and wraparound values.

The naive, loop-interchanged, and packed blocked variants each retain their actual loop/pack AST.
The blocked plan packs B into one row-padded panel and keeps one live output-tile accumulator.
An independent interpreter follows symbolic input tags and complete contribution multisets.
It checks ragged tails, exact reduction coverage, initialization, output ownership, physical indices, and scratch lifetimes.
The C emitter consumes that checked AST and allocation map.
Candidate labels and annotations do not prove these properties.

Each scratch allocation includes 64-byte alignment and physical padding.
The resource interpreter counts algorithmic reads and writes for pack and compute separately.
A set writes one word and reads its source cell, if present.
A multiply-accumulate reads both operands and its destination, then writes its destination.
These counts describe source-level operations, not cache misses or DRAM traffic.
A declared scratch capacity does not prove physical cache residency.

For a one-by-one output with reduction length two, the hand-worked model uses these counts.
Both row-padded scratch allocations contain sixteen words.

| Plan | Read bytes | Write bytes | Peak scratch bytes |
| --- | --- | --- | --- |
| Naive | 24 | 12 | 0 |
| Packed blocked | 36 | 148 | 128 |

| Budget | Initial bound |
| --- | --- |
| Request JSON | One MiB |
| Plan AST | 4,096 nodes, depth 64 |
| Evaluated checker work | 200,000 steps |
| Symbolic state | 65,536 cells and contribution entries |
| Native allocation payload | Sixteen MiB |
| Command deadline | Thirty seconds |
| Retained files | 4,096 |
| Retained bytes | Sixteen MiB |

Use `--request` for an explicit retained-format request.
Use `--samples`, `--batch`, `--timeout-seconds`, `--max-model-steps`, and `--max-plan-nodes` to set finite work bounds.
Use `--max-storage-mib` to bound retained output.
Native allocation checks apply before execution and inside the generated program.
Compiler RSS remains unavailable, and process limits are not a security sandbox.

The retained-file limit includes command outputs, the final report, and the bundle inventory.
The runner reserves space for these records before each command.

Ten plan mutations test missing tails, wrong packing strides, duplicate or missing reductions, accumulator resets, overlapping outputs, uninitialized panels, premature release, and resource understatements.
Two material substitution controls change checked plan or executable bytes before the actual invocation path.
The consumer must refuse both before process launch.
Parsing errors, unsupported profiles, exhausted bounds, resource refusals, build failures, timeouts, execution failures, and numerical mismatches retain distinct outcomes.
An exhausted control is incomplete evidence, not a detected fault.
Malformed plan objects retain an `invalid` failure report.

The report separates parsing/checking, source generation, compilation, allocation, packing, first use, steady kernel samples, and numeric validation.
Paired rounds rotate variant order on identical workload and build profiles.
Cold mode packs for each kernel invocation.
Reused mode packs once for immutable B within one process and one workspace lifetime.
Every new input or process causes fresh packing.
The report retains that preparation cost and binds panel reuse to exact B bytes and layout.

Uninstrumented kernel samples include the steady loop and result consumption.
Complete invocation estimates include native process time, numeric validation, and amortized parsing, checking, source generation, and plain compilation.
Instrumentation runs measure packing separately and never supply kernel comparison samples.
The report also records total experiment time before final report publication.
Fresh processes do not imply physically cold CPU caches.

The frozen decision policy uses the faster scalar schedule as the baseline for each held-out shape.
GO needs a geometric mean complete-cost ratio below 0.9 in both cold and reused conditions.
Complete measurements that miss this threshold report NO-GO.
Incomplete observations report INCONCLUSIVE.
A bounded qualification can pass with a NO-GO performance result.
No speedup is necessary for completion.

The bundle retains request, plans, models, checker revisions, generated C, exact executables, binary fixtures, tool/target/flag identities, commands, and raw results.
Replay validates all retained digests, recomputes bounded models, and executes the retained binaries without the original producer or compiler:

```sh
python3 runs/integer-matmul/inputs/integer_matmul/qualify.py \
  --replay runs/integer-matmul --out runs/integer-matmul-replay
```

Replay refuses changed inputs, plans, source, models, or executable bytes.
Its timing record identifies retained builds and does not charge old compilation time as a new build.
The evidence contains bounded schedule/resource checks and finite native observations, not a universal compiler theorem.

### Exact finite Gibbs reference

The [finite sampler fixture](../extensions/finite_mcmc/corpus.json) implements the bounded CPU reference in [issue #222](https://github.com/brittonr/compiler-lab/issues/222).
[AMARA](https://arxiv.org/html/2611.15167v1) supplies research motivation, not a hardware result for this project.
This profile does not change the scalar `llvm-pair` contract or add another workflow engine.

```sh
python3 extensions/finite_mcmc/qualify.py --out runs/finite-mcmc
```

The command needs Python 3 and a POSIX host for timed interpreter processes.
The output directory must be new.
The default population contains three models and six valid schedules.
It includes asymmetric categorical factors, a binary chain with independent phase targets, and explicit conditioning.
Both scan orders remain separate admitted cases.

The semantic profile uses finite categorical labels and ordered unary or pairwise factor tables.
Every table entry is a strictly positive rational pair `[numerator, denominator]`.
The last factor-scope dimension supplies the fastest row-major index.
The independent oracle enumerates original joint weights, applies evidence, and normalizes the exact target.
It derives each full conditional from original joint masses, not the candidate's factor collection or index maps.

Zero-weight constraints, fully conditioned models, and nonrational numeric profiles report `unsupported`.
Negative weights, duplicate identities, and malformed table dimensions report `invalid`.
The initial profile admits at most eight variables.
State, arithmetic, matrix, and trace exhaustion report `exhausted`, not a semantic rejection.
Operation-count limits follow the same rule.

The conditional IR records each target, ordered domain, read/write sets, factor contributions, table shapes, and index strides.
Admission compares every candidate conditional with the independent oracle on every admitted assignment.
The phase checker derives conflicts from original factor scopes.
No two targets in one phase can share a factor.
Greedy coloring proposes a schedule, but independent checks establish its inventory and conflict freedom.
A supplied plan must preserve the declared phase sequence.

Each phase follows explicit snapshot, draw, and commit operations.
Cached labels carry source versions.
The checker follows two sweeps to detect stale values that first appear after a complete cycle.
Actual interpretation follows the retained operations and publishes all pending phase targets together.
Each worker executes the retained source snapshot, not the producer tree.
The runtime consumer checks labels, versions, conditionals, random proposals, and commit effects against the original-table oracle.

The exact checker retains every phase matrix and their ordered sweep composition.
It checks nonnegative normalized rows and `pi * P = pi`.
Individual phases can preserve the target while leaving other labels fixed, so phase stationarity does not demand full-state reachability.
The report records full-sweep reachability and period separately.
Detailed balance remains descriptive: a nonreversible stationary systematic sweep can pass.
These finite checks do not establish a mixing rate.

The versioned `sha256-counter-rejection-v1` mapping indexes seed, sweep, phase position, variable identity, rejection attempt, and digest block.
It converts exact conditionals to integer intervals and retains rejected proposals.
Each case uses the base seed plus its declared case index, modulo 2^64.
An identical schedule and random mapping must reproduce its trajectory during replay.
Different valid scan orders need not produce equal traces.
The mathematical transition check assumes independent exact draws, not statistical independence of the seeded hash stream.

| Budget | Default |
| --- | --- |
| Request JSON input | One MiB |
| Full joint assignments | 256 |
| Original factor cells | 4,096 |
| Cumulative square matrix cells | 262,144 |
| Exact work steps | 2,000,000 |
| Rational numerator/denominator bits | 256 |
| Interpreter updates | 4,096 |
| Exact-stage or interpreter deadline | Thirty seconds |
| Retained files | 4,096 |
| Retained bytes | Sixteen MiB |

Use `--max-states`, `--max-steps`, `--max-fraction-bits`, `--max-matrix-cells`, and `--timeout-seconds` to bound the default request.
Use `--sweeps`, `--seed`, and `--max-storage-mib` for execution and retention settings.
An explicit `--request` names every model, phase proposal, optional supplied IR/plan, initial state, random protocol, and budget.

The input limit applies before retention or execution.
Replay preserves supplied request bytes, including compact JSON.
Each case shares one budget across its exact admission checks.
The interpreter and independent trace consumer use separate bounded budgets.

Retained byte limits start at 64 KiB, and file limits start at two final receipts.
The writer reserves report and inventory bytes before artifact writes.
It also reserves the process record before interpreter launch.
Replay checks retained byte totals before artifact hashes.
The worker retains an `exhausted` receipt when its result exceeds the output allowance.
These are bounded arithmetic, allocation-count, execution, and retention checks, not an OS security sandbox.

The model identity binds ordered domains, original factors, evidence, parameter version, normalization, and numeric profile.
Topology identities omit factor values and evidence labels but retain factor scopes and evidence-variable membership.
A compatible phase plan can survive a parameter change.
The changed model still needs new IR admission, exact transition evidence, and execution observations.
Changed topology, domain order, update rules, schedules, or numeric profiles cannot inherit incompatible evidence.

The controls cover wrong scopes/indices, omitted factors, swapped labels, missing updates, invalid phase coupling, stale caches, and misplaced commits.
A normalized matrix with the wrong stationary distribution must fail.
Byte-substitution controls cover models, IR, phase plans, and traces.

Completed controls remain in the report if a later check exhausts its budget.
The positive reuse control also retains its incomplete outcome.
Exhausted or unsupported control evidence cannot establish semantic rejection.
The report separates a successful topology-plan reuse control from rejected proposals.

The bundle retains the request, exact models, IR, graph, phase plan, matrices, checker sources, random mapping, process records, and seeded traces.
Replay reads retained IR and plans instead of regenerating candidate proposals:

```sh
python3 runs/finite-mcmc/inputs/finite_mcmc/qualify.py \
  --replay runs/finite-mcmc --out runs/finite-mcmc-replay
```

Replay verifies retained byte identities, repeats exact admission, executes the retained interpreter, and checks the complete trajectory.
It needs no original producer or model call.
A report uses GO for complete bounded reference feasibility, NO-GO for a semantic rejection, and INCONCLUSIVE for incomplete evidence.
The report marks compiled execution unavailable and sampled statistical claims unverified.
No compiler theorem, floating-point equivalence, accelerator result, hardware PRNG guarantee, or performance claim follows from this profile.

### Finite tensor-memory lifetimes

The [tensor-memory fixture](../extensions/tensor_memory/corpus.json) implements the bounded CPU experiment in [issue #221](https://github.com/brittonr/compiler-lab/issues/221).
It remains separate from the scalar case language, compiler admission, and hardware execution.
The [source closure](../extensions/tensor_memory/manifest.json) retains ggml revision `417a024b4fb6bc3116d41af7c067166a039bdf12` and its MIT license.
The backend interfaces and allocator supply design references, not a source-to-model proof.

```sh
python3 extensions/tensor_memory/qualify.py --out runs/tensor-memory
```

The command needs Python 3 and a POSIX host.
The output directory must be new.
Use `--request` for an explicit request with frozen graphs, plans, expected outcomes, and budgets.

The `compiler-lab-tensor-memory-u8-v1` profile uses fixed-size storage owners, contiguous views, and wrapping-U8 graph operations.
The operations are `copy`, `scale`, `add_const`, and elementwise `add`.
Views can overlap and use nonzero offsets.
The graph fixes the complete output observer and an explicit finite input domain.
The checker enumerates every Cartesian input row within that domain.
It does not claim coverage of other byte values or every asynchronous interleaving.

An independent logical evaluator computes immutable owner values without physical slots or candidate lifetime claims.
The physical interpreter uses byte arrays, slot epochs, and captured handles.
A task start captures handles, but its reads remain outstanding until its finish.
Rebinding a slot changes its epoch and leaves old handles stale.
Invalidation and scheduler reset preserve stale handles and bytes, so equal values cannot hide use-after-free.

The checker independently reconstructs each physical step, byte access, slot snapshot, and output observation.
It derives graph consumers, last uses, producer dependencies, and explicit allocation extensions through `allocation_dependencies`.
It checks outstanding readers and writes, future consumers, output leases, cross-stream completion, event signals, and waits.
False later trace evidence still fails after an earlier memory violation.
Malformed shapes remain `invalid`, unknown operations report `unsupported`, and explicit budget limits report `exhausted`.

The frozen corpus contains fifteen plans over sixteen input rows each.
Five legal sequential, asynchronous, alias, and extended-lifetime variants remain `safe`.
Ten unsafe variants produce `counterexample` records for early reuse, stale aliases, reset, allocation extensions, output invalidation, and event/data completion.
Counterexamples name the event and violation, with slot epochs and pending uses when applicable.
The artifacts retain complete byte traces and per-row checks, not only verdict labels.

| Budget | Default |
| --- | ---: |
| Owners | 8 |
| Views | 16 |
| Graph nodes | 8 |
| Plan events | 64 |
| Logical owner cells and physical slot cells | 64 each |
| Finite input rows per plan | 64 |
| Exact work steps per checker or interpreter | 200,000 |
| Canonical physical trace bytes per plan | 8 MiB |
| Command deadline | 30 seconds |
| Request input bytes | 1 MiB |
| Retained bytes | 16 MiB |
| Retained files | 4,096 |

Use `--max-steps`, `--max-input-rows`, `--timeout-seconds`, and `--max-storage-mib` to set command budgets.
An explicit request declares every budget.
File and byte checks reserve space for the final report and inventory.
Unexecuted cases remain incomplete when an earlier stage exhausts a budget.
A failed interpreter receipt preserves earlier complete rows when the receipt fits its byte allowance.
These are finite work and retention bounds, not an OS security sandbox.

The bundle retains requests, graph/plan identities, dependency analysis, logical references, physical traces, checker sources, pinned ggml sources, and process/tool records.
Byte-substitution controls refuse changed graph, plan, and trace artifacts.
Replay uses the retained checker and interpreter without the original producer:

```sh
python3 runs/tensor-memory/inputs/tensor_memory/qualify.py \
  --replay runs/tensor-memory --out runs/tensor-memory-replay
```

Replay verifies every retained digest and repeats the complete finite population.
It compares exact byte traces and counterexamples with the earlier evidence.
A top-level `pass` and GO mean that every declared model expectation and binding control matches, including deliberate unsafe controls.
An unexpected semantic result yields NO-GO, and incomplete evidence yields INCONCLUSIVE.
The report marks actual ggml execution `unavailable` and source correspondence `unverified`.
No real ggml, device, allocator, universal schedule, or kernel-proof claim follows.


### Checked native CLIF compilation

The `clif-checker` command qualifies the pinned Cranelift allocation checker on the current native host.
It executes `none`, `checked-none`, `checked-speed`, and `checked-speed_and_size` through separate bounded worker processes.
Ordinary `none` records allocation checking as `disabled`.
Checked modes set the actual `regalloc_checker` flag and retain requested and effective settings.

```sh
./target/debug/compiler-lab validate clif-checker \
  --timeout-ms 30000 --min-free-mib 128 --out runs/clif-checker
./target/debug/compiler-lab validate clif-checker \
  --replay runs/clif-checker --min-free-mib 128 --out runs/clif-checker-replay
```
A refused replay names the report path it read.
A refused replay names the differing field and both values.
A refused replay names the first differing index or the receipt count.

The positive fixture carries 96 integer states through block parameters and one through eight loop iterations.
Its 64 input pairs compare native output with an independent wrapping-arithmetic reference.
Actual allocator value locations supply stack ranges and later register ranges.
CLIF variable counts or frame size alone cannot establish spill/reload acceptance.

A separate regalloc2 control first allocates and checks valid SSA.
It then changes one operand allocation to the other live value.
Only the complete expected symbolic-value diagnostic satisfies the negative control.
Generic compiler failure, malformed allocation shape, and unrelated panics do not satisfy it.

Reports separate IR verification, allocation checking, pressure, native agreement, process failure, and replay identity.
A CLIF checker mode detail ends with one full stop.
A disabled or unreached checker never counts as accepted allocation evidence.
Timeout, unsupported compilation, and resource stops remain distinct from native output disagreement.
The pinned Cranelift checker uses a panic for its checker error.
The compilation record preserves that stage and its original diagnostic.

Retained receipts bind source bytes, CLIF, compiler executable and version, settings, target, ISA flags, disassembly, and machine-code identity.
Replay checks the original receipts before execution and compares fresh compilation identity after execution.
Changed subjects or profiles need new evidence.
This evidence does not establish complete compiler correctness or a final-machine-code theorem.

Checked compilation receipts precede native execution, so a worker signal cannot erase completed verifier and allocation results.
Replay can repeat retained compilation failures without a successful native result or disassembly.

Use `run --lane clif --clif-profile ordinary,checked` for generated cases.
The interpreter and shared evaluator remain semantic references for every selected mode.
Checked workers retain structured compilation records in campaign reports and replay bundles.
A checker pass cannot suppress a runtime mismatch.
See [benchmark instrumentation](benchmarking.md#select-workloads) before comparison of ordinary and checked timings.

### Bounded ELF facts

The `elf-facts` profile exports diagnostic observations over an explicit inventory.
It does not change native-candidate admission or exact-artifact proof policy.
The object 0.40.0 parser reads retained bytes in bounded child processes.
Pinned GNU readelf 2.46 independently checks class, endianness, machine, object type, entry, and needed libraries.
No input ELF executes, and no command invokes `ldd` or resolves an ambient library closure.
An ELF inventory refusal names the request path and keeps one final stop.

```sh
nix develop .#elf-facts
cargo build --locked --bin compiler-lab
python3 extensions/elf_facts/build.py \
  --clang "$ELF_FACTS_CLANG" --lld "$ELF_FACTS_LLD" \
  --out runs/elf-fixture
./target/debug/compiler-lab validate elf-facts \
  --request runs/elf-fixture/inventory.json --readelf "$ELF_FACTS_READELF" \
  --min-free-mib 128 --out runs/elf-facts
./target/debug/compiler-lab validate elf-facts \
  --replay runs/elf-facts --min-free-mib 128 --out runs/elf-facts-replay
```

The original fixture has one workload executable, two duplicate versioned providers, and a relocatable object.
It retains source bytes, build commands, tool identities, outputs, and the explicit inventory.
The builder uses unwrapped pinned clang and LLD with an AArch64 ELF target and no host libraries.
The builder never executes these files.

The request uses schema `1`, profile `elf-facts-v1`, and scope `explicit-input-inventory`.
Its `inputs` array declares every selected file with `locator`, `path`, and an optional BLAKE3 digest.
A null digest asks initial capture to freeze the actual bytes.
A supplied digest must match those bytes.
An optional `source_bundle` string links separate artifact provenance without granting execution or proof authority.

Locators contain one through 64 ASCII letters, digits, underscores, dots, or hyphens.
The first character must be a letter or digit.
Physical paths do not determine logical identity.
The report retains exact inputs under locator-based paths.
It marks the selected inventory complete only after every declared input exists and matches.
This does not establish a complete runtime dependency closure.

| Reviewed query | Observations |
| --- | --- |
| `dependencies` | Interpreter, needed libraries, SONAME, RPATH, and RUNPATH |
| `layout` | Raw section facts and checked half-open address and file ranges |
| `symbols` | Raw symbol identity, binding, visibility, type, and GNU version facts |
| `relocations` | Raw REL/RELA records with section, symbol table, index, offset, type, and addend |
| `candidate-providers` | Every eligible dynamic export with the same base name as an import |

Query definitions have exact retained text and BLAKE3 hashes.
Only these fixed definitions can execute.
Results use canonical logical and record order, independent of inventory order.
Unknown or duplicate query IDs cannot produce a successful empty result.

Provider rows retain duplicate matches, both symbol records, version comparison, and an explicit unobserved runtime-binding label.
An equal version does not establish the loader's choice.
Namespace, load order, preloads, IFUNC, TLS, and dynamic loading remain outside this diagnostic claim.
The profile establishes no ABI compatibility, safe upgrade, semantic equivalence, or kernel proof.
The report remains a separate artifact-fact companion, not a compiler HIR/MIR session or source-effect model.
An ELF facts detail ends with one full stop.
A refused inventory names its path.

| Bound | Default | Maximum |
| --- | ---: | ---: |
| Input files | 16 | 32 |
| Bytes per input | 16 MiB | 32 MiB |
| Total input bytes | 64 MiB | 128 MiB |
| Sections per input | 1,024 | 8,192 |
| Symbols per input | 16,384 | 131,072 |
| Relocations per input | 16,384 | 131,072 |
| Dynamic entries per input | 4,096 | 32,768 |
| Bytes per fact string | 16,384 | 1,048,576 |
| Extractor and query work | 1,000,000 | 8,000,000 |
| Output bytes | 16 MiB | 64 MiB |

An omitted `limits` object uses these defaults.
A supplied object declares every bound.
The shared process deadline and storage budget also apply.
The worker file-size limit bounds process output.
These are resource limits, not an OS security sandbox.

All extractor processes and queries share one work allowance.
Each worker receives only the work allowance that remains.
An output stop retains a small incomplete report that names `request.json` and `workers/`.

The parser supports ELF32 and ELF64 with declared endianness.
Non-UTF-8 names, sectionless dynamic ELF, compressed fact tables, and packed relocation formats report unsupported.
Independent header comparison supports AArch64, x86-64, and RISC-V machine labels.
An absent ELF feature has an explicit absence state, not an empty substitute for missing support.
Malformed, truncated, missing, or exhausted observations cannot mark the diagnostic complete.

A final storage stop also clears the completion flag.
GNU dependency names retain internal brackets and the exact interpreter annotation does not become part of the name.
The parser accepts ignored dynamic payloads and consistent GNU fallback labels.
Authenticated AArch64 packed relocations remain unsupported.

`runtime_bindings` is `not-requested` for this profile.
The report states that no admitted isolated ELF loader runner exists.
A request with `runtime_bindings: "required"` stays unavailable and cannot pass.
Candidate name matches never become observed interposition evidence.

Replay verifies every retained receipt before a fresh observation.
It binds exact input bytes, logical locators, producer, decoder, dependency lock, reviewed queries, scope, and limits.
It uses the retained independent-tool identity unless the caller supplies an identical tool.
Changed binary, query, producer, schema, or scope needs new evidence.
Replay needs neither original input paths nor the original working directory.
Each replay carries its own fresh raw observations and input copies.

Replay checks mandatory command and process archives against their declared tools, inputs, locales, and completion records.

The earlier report is a retained lineage reference, not authority for omitted historical files.
The current input and process receipts establish the new diagnostic observation.
The `complete` and `inventory_complete` fields describe this scoped evidence only.
`runtime_closure_complete` remains false.

### Synthesized netlist measurements

The `rtl-synthesis` command maps an admitted combinational candidate to generic cells.

```sh
./target/debug/compiler-lab validate rtl-synthesis \
  --reference src/validation/rtl_synthesis/fixtures/reference.v \
  --candidate src/validation/rtl_synthesis/fixtures/candidate-direct.v \
  --candidate src/validation/rtl_synthesis/fixtures/candidate-mask.v \
  --out runs/rtl-synthesis --min-free-mib 128
```

The pinned target is `yosys-generic-synth-v1`.
A retained request with another target stops at exit 2.
Each candidate closure passes five stages.
The identity stage refuses a candidate closure whose digests match the reference closure.
It also refuses a candidate closure that repeats an earlier candidate.
The interface stage reads every port declaration and needs one 64-bit `x`, one 64-bit `y`, and one 64-bit `out`.
Both the ANSI header and separate `input`/`output` lines count.
Only the top module body answers, so a neighbouring module cannot speak for it.
A commented `endmodule` does not end the body, so a note in the file cannot hide a port.
A port range counts its bits in either order, so `[0:63]` and `[63:0]` both read as 64 bits.
A port that follows a comma inherits the range of the name before it.
A narrower port reports `unsupported` with its width before any synthesis.
Yosys runs `hierarchy -check`, `synth -top <module> -flatten`, `check -assert`, and `tee -o <stats> stat -json`, then writes `netlist-<i>.v`.
Icarus builds the retained netlist with the Yosys simulation models, and `vvp` runs the same 64 boundary vectors.
Yosys then proves the admitted RTL and the mapped netlist equivalent with `read_verilog -icells`, `equiv_make`, `equiv_simple`, and `equiv_status -assert`.
A black box, an unknown cell, a logic loop, or an unproven miter fails the candidate.
A missing top module reports `harness_error`, because the caller named it.
A missing submodule reports `fail`, because the candidate closure is incomplete.

The synthesis proof applies the retained shared parameters to the reference top before elaboration.
The mapped netlist already holds those values, so the proof does not apply the overrides to it again.
Fresh runs and retained replay use the recorded parameter array.
A shared parameter that the reference does not declare causes `harness_error`.
An elaboration error is a harness error, not a failed equivalence claim.
Unproven equivalence cells still report `fail`.

`stat` counts are measurements at the `generic-synthesis` stage.
A `generic-cells` count and a `generic-wires` count bind the candidate, the netlist digest, the script, the tool closure, and the declared cell model.
The profile declares no constraint, seed, or clock.
`mapped-site-use`, `routed-timing`, and `power-estimate` stay `unsupported` because no FPGA part, characterized cell library, or power flow is pinned.
A compilation or simulation wall time is not a hardware delay.
Changed netlist logic, port mapping, cell model, source bytes, module, or parameter set changes the binding.
Replay reruns the whole flow from the retained closure.
Replay records whether each fresh netlist digest matches the retained digest.
A mismatch is a report field, not a stale report.

Optional `synthesis.json` metadata contributes digest comparisons only when its file resolves inside the bundle.
Otherwise, replay runs fresh checks without old digest comparisons.

A pass is a generic-netlist claim with an explicit trust boundary.
It is not a silicon or FPGA-bitstream proof.
It is not a timing, area, or power claim.

### Synthesis comparison under one key

```sh
./target/debug/compiler-lab validate rtl-comparison \
  --baseline runs/synthesis-baseline --candidate runs/synthesis-candidate \
  --out runs/rtl-comparison --min-free-mib 128
```

The profile is `rtl-comparison-v1`.
It consumes retained `rtl-synthesis` bundles and runs no synthesis of its own.
Each bundle needs a passing outcome, a retained request binding, retained sources, retained netlists, a frozen contract record, and both generic counts at one stage.
A changed netlist, request, or contract record fails the bundle before ranking.
The separate `request.json` must equal the request inside the report, so the two records cannot drift apart.

Each retained synthesis report must declare `trust_boundary` with non-whitespace text.
A blank declaration causes exit `2` before comparison, for either bundle role.
This check preserves declaration bytes and does not authenticate the provider.

The comparison checks `report.json`, `request.json`, `contract.json`, source files, and netlists under the same bundle path rules.
An external link or an invalid inventory path refuses the bundle before ranking.

Comparison checks report and request schemas against the synthesis format.
An unsupported request schema refuses admission even when its digest and separate request record agree.
Each retained request needs at least one reference source entry.
An empty `reference` inventory causes exit `2` before ranking, even when both request records and their digest agree.
Comparison also checks each source role against its inventory before ranking.

Each implementation can contain several source files.
The consumer reads the distinct `candidate_index` values from the retained request in numeric order.
All files with the same index belong to one comparison record.
This rule applies to baseline and candidate bundles.
`--candidate-include` adds source files, not implementations.

Each netlist, observation, and measurement `candidate` must match a `candidate_index` in the retained candidate source inventory.
An unmatched record causes exit `2` before ranking.
All measurement outcomes follow this rule, including `unsupported`.
A file that remains in the bundle does not replace a missing source entry.

Each `netlists` entry identifies one implementation through its `candidate` field.
The comparison rejects two entries with the same `candidate` value before ranking.
This error causes exit `2`, even when both netlist digests match their files.
The inventory order does not change implementation identity.

A top-level `pass` does not replace an implementation's stage evidence.
Each implementation needs exactly one `pass` observation for each of `synthesis`, `netlist-simulation`, and `netlist-equivalence`.
A missing or duplicate observation for those stages excludes the record.
Any non-pass observation for the implementation also excludes it.
Observations from other implementations do not satisfy those checks.
Missing or empty `observations` arrays supply no stage evidence.

These checks do not independently verify a tool result.
The consumer does not rerun simulation or equivalence checks.

Each generic measurement value must match the corresponding count in its candidate's retained netlist record.
A disagreement keeps the record inspectable but excludes it from percentage results and the Pareto frontier.
Consistency between report fields does not independently verify a count.

Each generic measurement needs nonempty `source` text.
An empty or whitespace-only source excludes the implementation from both ranked metrics and the Pareto frontier.
Its record and source omission remain inspectable.
A baseline with no admitted record causes exit `2` before a comparison report.
A comparison with no admitted candidate stays `unverified`.
The source declaration does not independently verify the count or identify an authenticated provider.

The comparability key freezes the schema, profile, target, contract identity, reference semantics, input domain, port layout, cell model, constraints, and implementation seed.
Module, parameter set, and stage also enter the key.
It also freezes reference source names and digests, `yosys_blake3`, and `simcells_blake3`.
These artifact digests identify the Yosys executable and its internal-cell simulation models.
The `reference_semantics` field holds the frozen contract's `reference` text.
The synthesis producer stores BLAKE3 artifact digests in fields named `sha256`.

The frozen contract needs nonblank strings for `id`, `reference`, `domain`, `ports`, `cell_model`, `constraints`, and `implementation_seed`.
Missing, null, non-string, empty, or whitespace-only values cause exit `2` before comparison reports.
The rule applies to either bundle role, even when both incomplete records match.
The check preserves nonblank declaration text.
Comparison key digests change because the key now includes `reference_semantics`, `domain`, and `ports`.
Recompute `--expect-key-sha256` values from the new report key.

The frozen `id` and `module` must match the retained request's `contract` and `module` strings.
Its `parameters` field must equal the request's ordered string array.
An empty array matches only a request with no parameters.
A missing or conflicting declaration causes exit `2` before comparison reports, even when the report and frozen contract agree.

A candidate bundle that is the baseline bundle refuses, because such a ranking proves nothing.
A refused baseline names the reasons that its record earned.
A key that differs from the baseline key makes the whole candidate bundle `incomparable`.
The report names that reason and states no percentage.
The comparison detail names the key mismatch when all candidate bundles are incomparable.

Both artifact digests come from the retained synthesis report's `tools` object.
Each digest uses 64 lowercase hexadecimal characters.
A missing or invalid digest causes exit `2` before comparison reports.
Installation paths do not affect these identities.
The extended key replaces earlier key digests.
The consumer does not authenticate these declarations or run the synthesis tools.

Each canonical bundle path can appear only once in a comparison.
A candidate path that resolves to another selected bundle causes exit `2` before any ranking report.
This includes relative aliases and symbolic links.
Distinct bundles remain eligible when their measurements or netlist digests match.

`generic-cells` and `generic-wires` belong to the `synthesis-estimate` family.
Both metrics declare `lower-is-better` and the `generic-synthesis` stage.
The admission check tests each metric's stage separately.
An empty or different stage excludes the record from ranking.
The improvement value is exact: `(baseline - candidate) * 1000000 / baseline`, truncated toward zero.
The pinned flow declares no uncertainty, so the report states that limit instead of an interval.
`mapped-site-use`, `routed-timing`, and `power-estimate` stay `unsupported` and never enter a frontier.
Physical observations, device latency, and cross-device ranking stay outside this profile.

Each `ranked` row names its zero-based `record` position in `records`.
This reference identifies the bundle, role, candidate, and retained netlist digest.
The row's `candidate` remains the number within its bundle, not a unique record identity.

The Pareto frontier keeps every point that no other admitted point dominates on both metrics.
Both `frontier` and `dominated` use zero-based positions in `records`.
Refused records retain their positions but do not enter either set.
Dominated records stay inspectable in `records` and `search_accounting`.
A baseline with no admitted record refuses the whole comparison.

A pass is a comparison of synthesis estimates with an explicit trust boundary.
It is not a mapped-area, timing, power, or silicon claim.

### Semantic trace and input witnesses

```sh
./target/debug/compiler-lab validate semantic-coverage \
  --case /tmp/gcase/case.json --out runs/semantic --max-evaluations 512
```

The profile is `semantic-trace-v1`.
It records the program locations that the reference evaluator actually reached for one concrete input pair.
It stays separate from compiler-region coverage, because a matched region says that syntax occurs.
Only an executed trace says that a path ran.
A wrong case schema names the case path.

The trace observes branch arms, switch arms and the default arm, loop iterations, buffer loads, buffer stores, and buffer overwrites.
A target inventory lists every location that the case structure can execute.
The search enumerates boundary pairs first.
It then mutates loop residues, branch pivots, and switch labels.
No solver runs, so the search strategy stays explicit and deterministic.
One budget counts evaluations, not seconds.
A budget stop leaves targets `unresolved` and reports the exact count.
The suite minimization pass keeps each witness that contributes a new target.
Every retained witness states its input pair, its reference result, and the locations that it established.

A count of one location or one evaluation reads in the singular.
`unreachable` stays empty.
`unreachable_evidence` states that no supported checker supplied unreachability evidence.
A location without a witness is unresolved, and it is not an unreachability claim.
The comparison binds the case digest, the evaluator identity, the candidate order, the targets, the witnesses, and the coverage.
A changed program, a changed evaluator, an invented coverage event, or a redirected witness fails replay.
The replay also compares the retained witness record with a fresh search.
A retained seed that differs from the case seed refuses.
The replay also binds the evaluation count, the search strategies, the unreachability evidence, and the termination.
Replay also accepts a guided corpus bundle, which retains `case.json` and `semantic.json` without a request record.

`run --semantic-budget <count>` stores one summary per evaluated case.
`guided --budget <count> --retention semantic` retains cases that add exercised targets.
The `both` retention value accepts either criterion.
`guided` writes the profile, the strategy, the budget, the seed, and the retention policy into `config.json`.
It writes `semantic.json` into each retained bundle.
Region coverage and semantic coverage stay separately labelled in `guided.json`.

A pass is a witness and coverage claim with an explicit trust boundary.
It is not an unreachability proof.
It is not a Lean or HOL kernel proof.

### Assembly cost estimates

```sh
./target/debug/compiler-lab validate mca \
  --llvm-mca /nix/store/3kng3lq3x887gb3f3ml6c95yqndp1igh-llvm-21.1.8/bin/llvm-mca \
  --model apple-m4 --out runs/validation-mca
```

The profile is `llvm-mca-v1`.
It compiles one retained Rust source at O2 and O3.
It extracts the `analyze` function from each assembly file.
The extractor keeps instructions and drops assembler directives.
It rejects a branch or call in the block.
It records the block range and the parent assembly digest.

The analyzer runs under one declared triple, CPU model, and iteration count.
The report records modeled iterations, instructions, total cycles, total micro-ops, dispatch width, micro-ops per cycle, IPC, and block reciprocal throughput.
Missing values stay null.
The return instruction is retained and its ignored program-counter updates are recorded.
The estimate covers one block, not the process.

Each candidate also compiles and runs a separate binary.
The observed process time is a separate column.
The comparison requires both modeled estimates and matching observed outputs.
A favorable estimate cannot override a semantic mismatch.

`--replay` verifies the source, assembly, blocks, analyzer output, tool hash, model, triple, and iteration count.
It reruns the analyzer on each retained block.
A changed block or output fails the replay.
An unlisted model or missing tool reports `unsupported`.

The model is `apple-m4` on `aarch64-apple-darwin`.
The tool is llvm-mca 21.1.8.
Only one straight-line block profile is qualified.

### Guarded memory observations

```sh
./target/debug/compiler-lab validate guard-memory --out runs/validation-guard-memory
```

The profile is `guard-memory-v1`.
It interprets three retained artifacts over a declared finite domain.
The artifacts are a guarded source, a hoisted faulty candidate, and a repaired candidate.
The command writes the model and each artifact into `artifacts` before it decodes them.
Thus the interpreter consumes retained bytes, not an in-memory construction.
The replay command reads the retained identity and artifacts, and it checks every digest first.

The model has four cache lines, a 32-byte line, and no initial tag.
The public probe sequence is 0, 1, and 8 through 11.
The guard accepts an index below 8.
The two secret variants place the data words at probe index 0 and probe index 5.
Those offsets map to cache lines 0 and 1.

The finite interpreter keeps final values and cache events separate.
The leak domain is the guard-false part of the sequence.
The source and repaired artifacts must keep the same event sequence across secret variants there.
The faulty artifact must expose a different event sequence, and the report retains the first witness.
The witness names the public index, both variants, and both events.

The transformation checker binds each source load to a candidate load with the same array, index register, and guard.
It rejects a dropped guard, a changed guard policy, and a guarded load before its requirement.
A pure arithmetic hoist is a positive control.

The command also runs negative controls.
They cover wrong guard polarity, a dropped dependency, and an omitted probe load.
They also cover a public data array, a changed initial cache, a changed line mapping, and a stale digest.
A changed model or artifact digest is incomparable or a harness error.
An oversized domain is `unsupported`.
A deadline stop is `timeout`.

The report binds the artifacts, the transformation, the model, the observer, the checker, the bounds, the domain, the property checks, and the witness.

A pass is a finite regression result.
It is not a compiler defect, a CPU cache observation, a speculation model, or a proof about untested inputs.

### Checked process traces

```sh
./target/debug/compiler-lab validate revisions \
  --check-lifecycle --out runs/checked-revisions --min-free-mib 128
```

`--check-lifecycle` checks captured `Session` events, including identity probes and compiler executions.
It does not exhaustively explore each subprocess.
Calls without this option use the static allocation-free `NoTrace` path.
Archives gain `lifecycle-trace.json` and `lifecycle-check.json`.
BLAKE3 hashes bind trace, command, process result, and compiled checker identity.

`lifecycle/checker.json` retains source snapshots and executable identity.
Runtime traces use schema 1 with at most 256 events.
An absent revision sequence names its path in the report.
Invalid terminal traces cause harness errors.
A refused process trace ends with one full stop.
Spawn and OS errors retain their classification and an explicit incomplete trace.
A valid trace cannot convert failure, timeout, or storage stop into success.
These records establish observed finite-trace conformance only.

### Lifecycle

```sh
./target/debug/compiler-lab validate lifecycle --out runs/lifecycle --min-free-mib 64

./target/debug/compiler-lab validate lifecycle \
  --trace runs/lifecycle/cases/normal-exit/trace.json \
  --out runs/lifecycle-import --min-free-mib 64
```

The lane uses pinned Stateright and native Rust, without Java or another external model checker.
It checks stdout capture and redirection, with and without storage budgets.
Native scenarios record actual EOF, status collection, stop, cleanup, and return events.

| Property | Rule |
| --- | --- |
| `TypeOK` | State fields stay within finite domains |
| `AtMostOneSignal` | At most one process-group termination request |
| `ReapedBeforeResult` | Child exit status precedes result selection |
| `StoragePrecedence` | Storage failure overrides success, failure, or timeout |
| `ResultMeaningful` | Result agrees with stop cause and exit status |
| `EventuallyReturns` | Every finite path returns under stated progress and OS assumptions |

The [model](../src/validation/lifecycle/model.rs) increases a strict finite rank on every transition.
Weak fairness excludes an infinite pause before an enabled event.
This is not general temporal-logic or TLA+ support.
Schema 3 separates model checks, observed executions, imported traces, deliberate controls, and model replay.
Reports bind configurations, results, traces, counterexamples, snapshots, native identity, and the compiled lockfile Stateright version with BLAKE3.

Imported schema 1 traces allow 64 KiB and 256 events.
Every imported trace passes admission before any model case runs, so an oversized or malformed trace refuses at once.
Unknown fields, unsupported schemas, incomplete traces, and trailing events cause rejection.
Controls test repeated termination, absent status collection, incorrect result precedence, and incomplete OS-error traces.
`model_replay` checks saved actions and states against the original model and configuration.
It does not execute the native program.
Imported traces establish conformance, not observed provenance.

The model abstracts time, output bytes, and process identifiers.
Detached descendants and guaranteed signal delivery stay outside scope.
Rust, Stateright, hash fingerprints, the host, and observations stay trusted.
Hash collisions remain a checker assumption.
The lane does not prove OS, Rust, signal-delivery, or compiler correctness.
Verus and Lean acceptance stay unchanged.

### Cache publication

This example needs both named Rust toolchains and both [daemon installations](workflows.md#compiler-daemons).

```sh
./target/debug/compiler-lab validate revisions \
  --toolchain 1.99.0 --alternate-toolchain 1.99.1 \
  --daemon rustd --daemon ra-jit --restart-daemons --out runs/cp --min-free-mib 64

./target/debug/compiler-lab validate cache-protocol \
  --trace runs/cp/cache-protocol/targets/reused-incremental/probe/trace.json \
  --out runs/cache-protocol --min-free-mib 64
```

Stateright checks publication and reuse eligibility.
An absent `--trace` file is an invalid argument, and the error names its path.
A trace that is not a file is invalid too, and the error says it is not a file at that path.
The same rule holds for the lifecycle and repair trace imports.
A malformed revision sequence reports an error that names the file.
A trace that is not a file is invalid too, and the error says it is not a file at that path.
The cache protocol report holds `cases`, `checker`, `assumptions`, and `concurrent_bounds`.
Compilers and daemons retain cache operations.
Each decision model has two request slots.
Executable and library protocols receive separate checks.
A deliberate stale-reuse failure must reproduce through model replay.

Recorded execution comparisons use the same exact UTF-8 byte contract as revision checks.
Legacy process records remain readable, but unknown encoding cannot establish a successful output match.
The execution archive must match the returned stdout and stderr byte evidence.

| Property | Rule |
| --- | --- |
| `SuccessfulResultMatchesInputs` | Success has the requested input key |
| `SuccessRequiresBuildOrValidReuse` | Success needs verified build or valid reuse |
| `SuccessRequiresArtifactIdentity` | Captured output matches artifact identity |
| `SuccessRequiresCurrentEpoch` | Result belongs to the current request and epoch |
| `SuccessRequiresRuntimeComparison` | Executable output and exit status match expectations |
| `FailedBuildCannotPublish` | Failed or unverified builds cannot publish |
| `EventuallyReports` | Every finite acyclic path reaches a final report |

Keys bind declared sources, transitive dependency sources, manifests, compiler records, and configuration.
Direct rustc keys also bind dependency artifacts.
Configuration includes ambient environment values, but reports retain digests instead of secret values.
These records do not describe every rustc file access.

Fresh builds delete previous outputs.
Failed builds cannot promote old snapshots.
Invalid successful publications fail the revision campaign.
Traces record compiler invocations, not internal cache hits.
Cache file counts do not prove reuse.

Daemon epochs bind socket device, inode, and change timestamps in `daemon-epochs/`.
A restart during a request prevents success.
Later requests can use valid persistent artifacts under a new epoch.
Inputs allow 4 MiB, 4,096 events, and 255 requests.
Unknown fields, stale identities, incomplete requests, and events after final results cause rejection.
Reports retain commands, immutable outputs, compiled model sources, and replayable counterexamples.

#### Concurrent build cache

```sh
./target/debug/compiler-lab validate cache-protocol \
  --actors 3 --keys 2 --check-lifecycle --timeout-ms 120000 \
  --out runs/cache-actors --min-free-mib 128
```

A separate model covers the real [BuildCache](../src/coverage_cache.rs).
`--actors` and `--keys` accept two or three and default to two.
It covers per-key and global locks, temporary installations, sealing, atomic publication, protected copies, eviction, interruption, and recovery.
Readers cannot use partial entries.
Binary and mapping identities must agree.

Eviction cannot interrupt protected copies.
Interruption cannot publish unsealed entries.
Each actor executes one bounded operation with at most one publication interruption.
Progress assumes fair enabled transitions and eventual OS lock release.
It does not cover arbitrary repeated crashes or OS failures.

Schema 2 retains bounds, model results, replay, native schedules, snapshots, and hashes.
The invalid model publishes before sealing.
Its saved counterexample must fail the same named property during replay.
This control does not establish a real cache defect.

| Native case | Observation |
| --- | --- |
| `publication-visibility` | Reader blocks until sealing and publication |
| `protected-copy-eviction` | Eviction blocks until both copies complete. The run copy stays unchanged. |
| `interrupted-publication-recovery` | SIGKILL leaves an unsealed installation. Recovery removes it before later publication. |

Native cases use real operations with synthetic executable and mapping inputs.
Socket barriers control order without timing-dependent sleeps.
Synchronized nonblocking lock attempts record real kernel refusals.
Normal calls retain blocking acquisition without probe allocation.
Failed copies remove only files that they create.
Existing artifacts and sealed entries stay unchanged.

Cases use two active logical actors even with larger model bounds.
Setup and recovery can start more processes.
Reports separate `model_replay` from `native_reproduction` and retain checked schedules, events, results, and file snapshots.
Publication and recovery cases link the invalid control and record prevention of its bad observation.
Errors, timeouts, storage stops, and incomplete schedules cannot pass.

Native evidence covers selected safe prefixes, not all native schedules or liveness.
The model assumes advisory locks, atomic same-filesystem rename, enough storage, and no external cache writer.
It does not prove power-loss durability, compiler outputs, upstream cache internals, or OS correctness.
Imported traces, compiler markers, Rust, Stateright fingerprints, the host, and file capture stay trusted.
Proof acceptance stays unchanged.

### Installed isolation controls

```sh
nix run . -- validate isolation --out runs/isolation --min-free-mib 64
```

macOS prevents nested sandbox creation during Nix builds.
Installed controls test kernel restrictions outside that sandbox.
The package runs its library tests only, because a binary test needs tools that the build sandbox lacks.
Checker and generator policies stay unchanged.

Controls check frozen-file and trusted-tool write rejection, case output, generator results, and private temporary files.
Network controls use the same child and local TCP listener before, during, and after restriction.
Denial needs probe JSON and an OS permission error.
Launch failure does not count as denial.
Reports retain bytes, permissions, OS errors, commands, snapshots, and executable hashes.
The report holds `cases`, `executables`, and `source_snapshots`.

### Native Linux candidate boundary

The Linux candidate runner needs an eligible host.
The host is a non-root Linux AArch64 host.
It supplies unprivileged user namespaces and the Debian 13 ARM64 toolchain.
Install `bubblewrap gcc libc6-dev clang-19 llvm-19 lld-19 musl-dev jq`.
The runner denies network access.
It admits only named read-only tools, libraries, and inputs.

A missing prerequisite or a failed policy probe stops the run.
The run then starts no candidate.
The [control script](../src/native_candidate/check-linux.sh) keeps that fail-closed policy.
Build the CLI on the eligible host.
Run the host control first on any host:

```sh
nix develop --command cargo build --locked
sh src/native_candidate/check-linux.sh target/debug/compiler-lab --host-control
```

An ineligible host reports `isolation_unavailable` before any tool launch.
The control refuses a report with a `linux-stages` directory, an `isolation-*` stage record, a candidate object, a final byte file, or a tool identity.
The control applies to a non-Linux host, a non-AArch64 host, and a root or elevated process.

Run the refusal rows and the full control on an eligible host:

```sh
sh src/native_candidate/check-linux.sh target/debug/compiler-lab --refusals
sh src/native_candidate/check-linux.sh target/debug/compiler-lab
```

The full control checks assembly, inspection, runner build, and execution.
It also checks a wrong result, a denied private read, a malformed assembly, and a deadline.
It retains a policy digest and a cleanup state for each stage.
The unavailable control needs only an ineligible host:

```sh
sh src/native_candidate/check-linux.sh target/debug/compiler-lab --unavailable
```

The [refusal matrix](../src/native_candidate/fixtures/linux-refusals.json) keeps these rows apart:

| Row | Outcome | Distinguishing evidence |
| --- | --- | --- |
| Guest receipt | `excluded_evidence` | The target matrix keeps `guest` null. It excludes Apple-container guest receipts and teacher runs. |
| Missing Bubblewrap | `isolation_unavailable` | The detail names `/usr/bin/bwrap`. No `linux-stages` directory exists. |
| Missing namespace | `isolation_unavailable` | The detail names the namespace probe. No assembly stage record exists. |
| Denied private read | `malformed_assembly` | The detail names the synthetic private path. The assembly stage record is `verified`. |
| Missing target tool | `isolation_unavailable` | The detail names the absent `/usr/bin` tool. No `linux-stages` directory exists. |
| Malformed candidate bytes | `malformed_assembly` | The detail names the assembler diagnostic. It does not name the private path. |

The denied private read and the malformed candidate share one outcome label.
Their stage evidence and detail differ.
A guest receipt and a teacher receipt are not native boundary evidence.
Only a verified stage record with a policy digest supports a native stage.

A row that the host cannot exercise stays `not_observed`.
The evidence file names each row as `observed` or `not_observed`.
A `not_observed` row supplies no refusal evidence.

The Linux model target matrix keeps host, guest, artifact target, and stage status apart.
The `aarch64-unknown-linux-gnu` runtime stays `not_run` without a matching host.
The `x86_64-unknown-linux-gnu` runtime stays `isolation_unavailable`.
The teacher and mnemonic stages do not supply candidate execution.
The guest arm supplies no native Linux host evidence.

The campaign worker uses the same host policy.
The isolated campaign selects the worker with `--execution-policy linux`.
It keeps C compilation and execution and CLIF work outside the trusted parent.
A selected stage without a worker path reports unavailable.
The report keeps the requested and effective policy and the tool identities.
Replay refuses when the retained policy is absent.

These stages remain unverified:

- Native assembly and inspection on the selected host.
- Native execution, buffer results, and ABI results.
- A wrong result and a deadline on the selected host.
- Replay with the retained policy and artifact identity.
- Timing from the kernel batch.
- The isolated campaign worker path for C and CLIF cases.
- Native x86-64 candidate admission and execution.
- A mnemonic roundtrip with the pinned Linux tools.

No eligible host supplied these results.
This section records no native execution, replay, or timing result.

### Repair acceptance protocol

```sh
./target/debug/compiler-lab validate repair-protocol \
  --out runs/repair-protocol --min-free-mib 64
```

This finite Stateright lane checks acceptance models and concrete event traces.
It produces no new proofs.

The same run enumerates 50,176 typed production evidence records.
It checks that the production admission decision equals the protocol decision for each record.
The report keeps the theorem `production_admission_refines_finite_repair_protocol_v1`, the core source digest, and the accepted and rejected counts.
The check covers the finite decision abstraction only.
It does not prove the verifier implementations, the checker closure, or host behavior.

| Property | Acceptance rule |
| --- | --- |
| `AcceptedRequiresFrozenClaims` | Original source, contract, and harness bindings |
| `AcceptedRequiresExecutablePolicy` | Executable preservation or selected frozen-harness policy |
| `AcceptedRequiresCandidateIdentity` | Candidate, source, and checker identities agree throughout verification |
| `AcceptedRequiresBothVerifiers` | Pinned Verus and Lean pass |
| `AcceptedRequiresAssumptionAudit` | Native Lean assumption audit passes |
| `EventuallyDecides` | Every finite acyclic path accepts or rejects |

Each checked repair row links an `acceptance_trace`.
Repair checks the trace before it returns the row.
The trace records frozen claims, executable policy, source binding, verdicts, audit, final identities, and decision.
Later matching identities cannot clear earlier mismatches.
Unknown or unsupported results, timeouts, storage limits, and checker errors cannot produce acceptance.

`--trace path/to/acceptance-trace.json` imports schema 1 traces with at most 64 KiB and 128 events.
Unknown fields, duplicate stages, absent acceptance stages, and events after a decision cause rejection.
Controls include unsafe early acceptance and deliberate trace changes.
Reports retain counterexamples, commands, snapshots, and hashes.

Imported events stay caller-supplied observations.
Conformance does not prove a candidate, verifier, or compiler correct.
Contract checks, hashes, verdicts, assumption audits, Rust, Stateright fingerprints, and the host stay trusted.
The final checker identity audit stays active.
See [proof workflows](proof-workflows.md) for repair execution.

### Veil 2.0 cross-check

The three finite protocol models above also exist as Veil 2.0 transition systems.
Veil is a Lean 4 framework with an explicit-state model checker, a temporal model
checker, and an invariant synthesizer.
It is a second checker built on separate foundations, not a replacement.
The lane is opt-in, and the report keeps Stateright as the trusted checker.

```sh
python3 nix/setup-veil.py --evidence runs/veil-repin-issue276
```

The setup command pins `verse-lab/veil` at
`578ec0b77a0936cb502e15bdb468047211abd6b9`, and it pins Lean 4.35.0.
It reads `lake-manifest.json` and fails closed when the checkout revision,
`lean-toolchain`, Lasso URL, or Lasso revision drifts.
The same manifest pins Lasso at
`74515461312c16e466a0fbd1f0debc1acae564ad` (Apache-2.0).
Veil consumes that revision in its `#temporal_check` path.
The receipt records every dependency revision.
The re-pin run on build-host passes the repair and cache temporal checks.
The concurrent temporal check keeps its verdict, then panics in the native compile with exit 1.
The trusted SMT goal count is 55 at both pins.
The control verdicts and state counts match the issue 52 table.
The `#updr` result stays unsupported.
The [re-pin receipt](../validation/veil/re-pin-276.json) records the result.
The issue 52 evidence keeps its old pin and its separate output directory.

#### Dive 0.1.0

The [Dive receipt](../validation/dive/receipt.json) pins the x86-64 Linux release at `v0.1.0`.
The tag commit is `94cbbed9ae02ad3d30bbe2191bd2619a839b8795`.
The archive SHA-256 is `cf0a0e2ac8fdccc2c7c73ca563ee567703a64b9ebd7f418eca6a4102263ab65d`.
The binary reports `dive 0.1.0 (v0.1.0-0-g94cbbed9)`.
The repair acceptance transcription and the `dive check` ran.
The check exits 0 in 16 ms with liveness enabled.
The concurrent BuildCache check exits 0 in 163 ms with no counterexample.
The cache decision check exits 13 with a lasso counterexample.
The lasso persists with `Begin` and `NextRequest` fairness and returns to state 2.
The Dive graph has 1033 retained rows.
The lane is default off.
This record tracks [#264](https://github.com/brittonr/compiler-lab/issues/264).

The models live in [`validation/veil`](../validation/veil).
Each Veil action is named after one Stateright `Action` variant, and the
guards, the ranks, and the bounds follow the Stateright model.
The verdict and phase sorts are Veil enums, and the actor and key sorts are
`Fin` instances that carry the Stateright bounds.
Two theory functions supply the identities that Stateright derives from
indexes, `populatedIdentity` and `actorIndex`.

| Stateright property | Model | Veil clause |
| --- | --- | --- |
| `AcceptedRequiresFrozenClaims` | Repair acceptance | `safety [AcceptedRequiresFrozenClaims]` |
| `AcceptedRequiresExecutablePolicy` | Repair acceptance | `safety [AcceptedRequiresExecutablePolicy]` |
| `AcceptedRequiresCandidateIdentity` | Repair acceptance | `safety [AcceptedRequiresCandidateIdentity]` |
| `AcceptedRequiresBothVerifiers` | Repair acceptance | `safety [AcceptedRequiresBothVerifiers]` |
| `AcceptedRequiresAssumptionAudit` | Repair acceptance | `safety [AcceptedRequiresAssumptionAudit]` |
| `EventuallyDecides` | Repair acceptance | `temporal [EventuallyDecides]` |
| `SuccessfulResultMatchesInputs` | Cache decision | `safety [SuccessfulResultMatchesInputs]` |
| `SuccessRequiresBuildOrValidReuse` | Cache decision | `safety [SuccessRequiresBuildOrValidReuse]` |
| `SuccessRequiresArtifactIdentity` | Cache decision | `safety [SuccessRequiresArtifactIdentity]` |
| `SuccessRequiresCurrentEpoch` | Cache decision | `safety [SuccessRequiresCurrentEpoch]` |
| `SuccessRequiresRuntimeComparison` | Cache decision | `safety [SuccessRequiresRuntimeComparison]` |
| `FailedBuildCannotPublish` | Cache decision | `safety [FailedBuildCannotPublish]` |
| `EventuallyReports` | Cache decision | `temporal [EventuallyReports]` |
| `no partial entry reaches a reader` | Concurrent BuildCache | `safety [NoPartialEntryReachesReader]` |
| `copied binary and mapping identities agree` | Concurrent BuildCache | `safety [CopiedIdentitiesAgree]` |
| `eviction cannot interrupt a protected copy` | Concurrent BuildCache | `safety [ProtectedCopyNotInterrupted]` |
| `interruption cannot publish an unsealed entry` | Concurrent BuildCache | `safety [UnsealedEntryNotPublished]` |
| `bounded operations complete after at most one interruption per actor` | Concurrent BuildCache | `temporal [BoundedRoundsComplete]` |

Every temporal property needs a fairness assumption, because the temporal
checker also explores runs that take no enabled action.
The repair model assumes weak fairness of `reject`, and the other two models
assume weak fairness of `nextRequest` and `releaseLocks`.
Each non-complete state enables one of those actions, so the assumption matches
the Stateright `eventually` property.

Distinct-state counts on this host, with the default bounds:

| Model | Stateright | Veil | Verdict agreement |
| --- | ---: | ---: | --- |
| Repair acceptance | 1280 | 1280 | pass, both |
| Repair acceptance, unsafe control | 1675 | 1675 | all five safety clauses fail |
| Cache decision, executable | 583 | 583 | pass, both |
| Cache decision, library | 548 | 548 | pass, both |
| Cache decision, stale control | 635 | 635 | `SuccessfulResultMatchesInputs` fails |
| Concurrent BuildCache, two actors and two keys | 7628 | 7628 | pass, both |
| Concurrent BuildCache, two actors and three keys | 35549 | 35549 | pass, both |
| Concurrent BuildCache, three actors and two keys | 270354 | 270354 | pass, both |
| Concurrent BuildCache, unsealed control | 10296 | 10296 | `UnsealedEntryNotPublished` fails |

The unsafe repair acceptance control is the mutation in both checkers.
Stateright reports `AcceptedRequiresFrozenClaims` after two steps, and Veil
reports all five clauses after the same `init`, `accept` steps.
The other controls change one configuration value each, and both checkers
reject the result.

Wall time and peak memory at the issue 52 pin:

| Checker | Work | Wall time | Peak memory |
| --- | --- | ---: | ---: |
| Stateright | `validate repair-protocol`, 36 cases | 1.8 s | 14 MiB |
| Stateright | `validate cache-protocol`, 10 cases | 1.8 s | 14 MiB |
| Veil | repair acceptance model check and temporal check | 24 s | 1.4 GiB |
| Veil | cache decision model checks and temporal check | 23 s | 1.4 GiB |
| Veil | concurrent model checks and temporal check | 31 s | 1.5 GiB |

The Veil numbers include Lean elaboration of the model, and the Stateright
numbers do not include a Rust build.
The 2 to 20 times speed claim in the Veil 2.0 announcement is about Veil
against TLC, and this lane does not check it.

#### Issue 276 re-pin measurement

The [receipt](../validation/veil/re-pin-276.json) records the pins, per-check results, gate, and the unsupported `#updr` outcome.
The issue 52 lane used Veil `57447722e7f25f06c75cff8735d10d41697afc14`.
Issue 276 reruns the same models at Veil
`578ec0b77a0936cb502e15bdb468047211abd6b9` and Lasso
`74515461312c16e466a0fbd1f0debc1acae564ad`.
The models, bounds, and trust settings do not change.

| Check | Verdict | Exit | Wall time | Peak memory |
| --- | --- | ---: | ---: | ---: |
| `RepairAcceptance` | no liveness violation, 1 property, 1280 product states | 0 | 18.7 s | 1314 MiB |
| `CacheDecisionRun` | no liveness violation, 1 property, 583 product states | 0 | 15.6 s | 1368 MiB |
| `ConcurrentBuildCacheRun` | no liveness violation, 1 property, 7628 product states | 1 | 31.4 s | 1527 MiB |
| `RepairAcceptanceProof` | five safety clauses pass | 0 | 10.3 s | 1443 MiB |

The three concurrent safety checks explored 7628, 35549, and 270354 states.
The cache safety checks explored 583 and 548 states.
The repair safety check explored 1280 states.
Every count matches the issue 52 table.
The control runs keep their expected refusals and counts: 1675, 635, and 10296.

| Measurement | Issue 52 pin | Issue 276 pin |
| --- | --- | --- |
| Repair temporal check | verdict retained with a nonzero exit after a panic | pass, exit 0, no panic |
| Cache temporal check | verdict retained with a nonzero exit after a panic | pass, exit 0, no panic |
| Concurrent temporal check | not recorded separately | verdict retained, panic and compile error, exit 1 |
| Repair trusted SMT goals | 55 | 55 |
| Distinct-state counts | table above | same counts |

The concurrent temporal check prints its liveness verdict.
Its background native compile then panics.
The compiler also reports that `main` may not access
`instToJsonUnit_proofWidgets`, which ProofWidgets marks as `meta`.
The receipt keeps the verdict, the panic marker, and exit code 1.
This result is a native-compile residual, not a counterexample.

The repair and cache temporal checks do not panic at this pin.
The issue 52 panic after the verdict does not recur for those two checks.

The stale cache control names two clauses at this pin:
`SuccessfulResultMatchesInputs` and `SuccessRequiresBuildOrValidReuse`.
The issue 52 note named the first clause.
The state count stays 635, and the control still fails.

Lasso's soundness, completeness, and TLC comparison remain the authors' claims.
This lane does not measure them.

The setup command checks each expected pass and control violation.
An unexpected exit code, a missing verdict, or a changed trusted-goal count fails the command.
A native panic after a verdict also fails the command, and the evidence stays in place.
The issue 276 evidence records the concurrent panic as the only gate failure.

The proof commands run in `RepairAcceptanceProof.lean`.
`#check_invariants` proves the five safety clauses inductive under the safe
acceptance configuration, with 55 SMT goals trusted.
`#updr` stops with a pipeline limitation: IC3 cannot translate the enum sorts.
That result is unsupported, not a counterexample.

Limitations:

- At the issue 276 pin, the concurrent temporal check exits 1 after its verdict.
  Its background native compile panics, and the generated `main` reaches a
  `meta` declaration from ProofWidgets.
  The verdict line stays in the report.
- The issue 52 pin recorded a panic after the temporal verdict.
  That panic does not occur for the repair and cache checks at the issue 276 pin.
- The models are hand translations. Agreement is evidence for the selected
  bounds, not a proof about Veil or Stateright.
- The lane does not replace Stateright and does not change any trust,
  verdict, or replay semantics above.

### Dive 0.1.0 cross-check

Dive is a Rust TLA+ checker without a JVM or Lean dependency.
It is a second opt-in arm beside Veil, and it does not replace Stateright.
The hand transcriptions live in [`validation/tla`](../validation/tla).
The runner is [`validation/tla/run.py`](../validation/tla/run.py).

```sh
python3 validation/tla/run.py --dive .tools/dive/target/release/dive
```

The arm pins Dive 0.1.0 at
`94cbbed9ae02ad3d30bbe2191bd2619a839b8795`.
The binary is a source build.
The macOS link removes the mimalloc global allocator, because that object needs
a GCC emulated-TLS symbol.
The runner records the build note and fails on a count or verdict mismatch.
Each configuration keeps the Stateright action names, invariants, and bounds.
The repair specification assumes weak fairness of `Reject`.
The concurrent specification assumes weak fairness of `Next`, which covers
every actor.

| Model and bounds | Stateright and Veil | Dive | Verdict |
| --- | ---: | ---: | --- |
| Repair acceptance | 1280 | 1280 | pass, both |
| Repair acceptance, unsafe control | 1675 | 1675 | pass, both |
| Cache decision, executable | 583 | 583 | pass, both |
| Cache decision, library | 548 | 548 | pass, both |
| Cache decision, stale control | 635 | 635 | `SuccessfulResultMatchesInputs` fails |
| Concurrent BuildCache, two actors and two keys | 7628 | 7628 | pass, both |
| Concurrent BuildCache, two actors and three keys | 35549 | 35549 | pass, both |
| Concurrent BuildCache, three actors and two keys | 270354 | 270354 | pass, both |
| Concurrent BuildCache, unsealed control, no invariant | 10296 | 10296 | pass, both |

The unsafe repair control fails each safety clause when checked alone.
Dive stops at depth 2, after `init` and `Accept`, for all five clauses.
The unsealed control with the four safety clauses stops at depth 6, and
`UnsealedEntryNotPublished` fails.
The stale cache control fails `SuccessfulResultMatchesInputs`.
The executable and library cache temporal checks pass under weak fairness of
`Next`.
A Stateright `eventually` property has no stuttering run, so a TLA+
specification needs a fairness assumption that excludes stutter.
The [receipt](../validation/tla/receipt.json) records each command, count,
verdict, depth, and the pinned tool revision.

The cache `Bind` guard uses LET-bound next values.
A variant that reads the same primed values in the guard loses states in
Dive 0.1.0.
A Dive verdict is a bounded model-check result, not a Verus proof.
The default lanes stay unchanged.

### Elixir process-types prototype

The opt-in arm checks the pinned prototype for arXiv 2611.26563.
It needs an Elixir 1.20.4 compiler and the pinned prototype under `.tools`.
It does not join any default command.

```sh
nix shell nixpkgs#beamPackages.erlang -c python3 \
  validation/elixir_process_types/run.py \
  --elixir .tools/elixir-1.20.4/bin/elixir \
  --prototype .tools/elixir-process-types
```

The runner checks the prototype revision, the Elixir series, the test suite,
one accepted example, and one rejected example.
The test suite passes 239 tests and excludes one slow test.
`examples/server_decorated.exs` is accepted.
`examples/server_errors.exs` is rejected with errors on lines 55 through 58.
The [receipt](../validation/elixir_process_types/receipt.json) records the
pins, commands, outputs, and observed results.

The prototype is pinned at
`2cda5f21a99f5d6f92004be6da0d498c36fb6add` (version 0.2.0, Apache-2.0).
Its vendored type representation is pinned at
`3db494d4039b5786e92167cc18368aa4ba36733f`.
The host built Elixir 1.20.4 from source with Erlang/OTP 28.
The runner uses no playground and no author timing target.
The dependency fetch reports security advisories for the prototype
dependencies.
The arm checks types only and never runs the program.
The default lanes stay unchanged.

### Elixir HLS co-simulation

The opt-in arm compiles one pinned `defhls` function and records the author's co-simulation.
It needs Elixir 1.18 or later, the CIRCT 1.160.0 release binaries, and Icarus Verilog.
It does not join any default command.

```sh
nix shell nixpkgs#elixir nixpkgs#python3 -c \
  python3 validation/elixir_hls/run.py \
  --elixir-hls .tools/elixir-hls \
  --circt-bin .tools/circt-1.160.0/bin \
  --out validation/elixir_hls/receipt.json
```

The runner writes the README `stream_kernel` fixture and runs `mix ehls.compile`.
The task emits a SystemVerilog circuit and simulates it against the same Elixir function.
The pinned kernel passes 2011 vectors with zero errors.
The author's report gives a latency of 2..2 and three pipeline buffers.
A missing tool produces an `unsupported` receipt and exit code 0.
The [receipt](../validation/elixir_hls/receipt.json) records the pins, versions,
command, observed result, and emitted artifacts.

Elixir HLS is pinned at `5a184f04300c054e6e35c3cd5c3db9f70ab49c1d`
(version 0.1.0, Apache-2.0).
CIRCT is pinned at release `firtool-1.160.0`.
The static macOS arm64 bundle has SHA-256
`5ec3f4765b38032a5f7abfab693819d5d14768f0ce2dfcde0b91e6cdc354e68a`.
A Linux host uses the `circt-full-static-linux-x64` bundle.
The host ran Elixir 1.18.6 with Erlang/OTP 28 and Icarus Verilog 13.0.

The co-simulation compares the circuit with the same Elixir function that generated it.
It checks pipeline consistency, not an independent reference.
The Elixir function is not a reference RTL for compiler-lab issue 126 or issue 178.
The author board, radio, and performance claims are not test targets.
The arm is default off and adds no HLS lane to the nightly campaign.

## Compare JSON Schema-generated Rust with an independent validator

```sh
./target/debug/compiler-lab validate json-schema --out runs/json-schema
```

The lane generates Rust with typify 0.10.1 for nine draft-07 schemas and four controls.
It checks 32 instances with the independent jsonschema crate.
The schemas cover bounds, required and additional properties, enums, consts, and nullable fields.
They also cover recursion, Rust keywords, overlapping `oneOf` and `anyOf`, defaults, absent versus null fields, and one external type.
The valid instances must round-trip, and the invalid instances must be rejected by both.
The below-minimum record instance and the const status instance are the expected typify limits.
The overlapping `oneOf` instance is a known mismatch.
The default fixture records an inserted default as a round-trip mismatch.
The absent fixture records a null field omitted on serialization as a round-trip mismatch.
The external schema uses `x-rust-type` with an allowlist of `std@1.0.0`.
It round-trips a `PathBuf`.
The external-denied control names `serde_json` and records an expected generation rejection.
The collision schema records an expected generation rejection for a Rust name collision.
The false schema records an expected generation rejection.
The compile-failure control checks that a planted generated build fails.

The report records each schema, generated Rust, toolchain, generator, oracle, and per-instance result.
It also records the typify and jsonschema lockfile pins and the lockfile digest.
The lane is bounded to nine generated schemas, 32 instances, and four controls.
Repeated runs reproduce the generated digests and classifications.
It does not establish full JSON Schema compliance or an API wire contract.

## Compare a host and pinned LLVM toolchain

```sh
./target/debug/compiler-lab validate hermetic-llvm \
  --hermetic-root /path/to/llvm \
  --hermetic-clang /path/to/clang \
  --out runs/hermetic-llvm
```

The lane compiles three fixed C cases with the host clang and the pinned clang.
It uses the same C flags for both drivers.
The flags fix the optimization level, the stack protector, and the frame-pointer policy.
The lane writes normalized LLVM IR and an executable for each case.
It runs `opt -O2` and `llc -filetype=obj` on both IR files.
It links both objects with the pinned clang and a fixed output basename.
It compares the normalized IR bytes, the object bytes, the linked bytes, and the run output.
A missing object or link keeps the case `unverified`.
It records both clang versions and the `opt`, `llc`, and `llvm-link` identities.
The driver-built executable digests stay in the report without an equality claim.
A differing case stays `unverified` and keeps both artifacts.
A missing root or tool reports `unsupported`.
The lane checks build reproducibility, not compiler correctness.

## Compare native Rust with the JVM codegen backend

```sh
./target/debug/compiler-lab validate jvm \
  --cargo-jvm .tools/jvm-backend/cargo-jvm/target/release/cargo-jvm \
  --backend-root .tools/jvm-backend \
  --out runs/jvm
```

The lane runs `cargo jvm setup` once and then the ten default conformance fixtures.
It compares JVM stdout with the native reference and the frozen expected output.
It binds the backend dylib, `cargo-jvm`, and runtime jar before and after the run.
The lane records the setup output, toolchains, and every case.
A mismatch marks the case unverified.
A missing backend or tool reports `unsupported`.
The lane stays default-off and outside the default test suite.

## Compare generated SQL query Rust with SQLite

The `sql-rust` check uses one fixed table, query, and row set.

```sh
./target/debug/compiler-lab validate sql-rust --out runs/sql-rust
```

The check writes a Rust program for `SELECT id, value FROM items WHERE value >= 3 ORDER BY id`.
It compiles and runs the generated Rust and runs the same query through `sqlite3`.
The normal run must match both row sets.
`--negative-control` drops the predicate, and the check passes only when the rows differ.

The report records the query, rows, toolchain, SQLite version, generated Rust, both processes, and both row sets.
The lane is bounded to one table, one query, and four rows.
It does not establish a general SQL-to-Rust compiler or an API wire contract.

### Caller-supplied LLVM pairs

`validate llvm-pair` reads one versioned pair request and binds both LLVM modules.
The profile is `llvm-pair-v1`.
It admits loop-free, memory-free integer functions only, and it refuses the rest before any check.

```sh
./target/debug/compiler-lab validate llvm-pair \
  --request src/validation/llvm_pair/fixtures/pair.json \
  --out runs/llvm-pair
```

The request names both module paths, both entries, both target triples, both data layouts, the argument types, the result type, the calling convention, the attributes, the input domain, the poison policy, the relation, its direction, and the permitted externals.
A path resolves against the request directory.
A refused pair request names its path.
The input domain is machine-readable and starts with the single value `all-u64-pairs`.
Any other domain reports `unsupported`, so descriptive metadata never narrows a checked claim.

Native replay rejects body references to non-intrinsic external symbols before driver creation.
`permitted_externals` does not define an ABI or shared process state for host functions.
References to the retained entry still use the caller's permission list.
Permitted LLVM intrinsics still use the existing admission rules.
Both modules and both poison policies use this rule, including retained replay.
Unused declarations, names, labels, comments, and metadata strings do not supply external references.

A written request retains `request.json` and both module copies under `source/` and `target/`.
`--replay <RETAINED>` reads those copies and their binding. A changed module or request refuses before any check.
A replayed report names its retained bundle in `replay_of`.
The refusal names the part that changed: the request, the modules, or both.
An older binding without part digests reports that the binding differs from its recorded digest.

The definition check compares decoded LLVM entry names with the request.
`@scale_add`, `@"scale_add"`, and `@"scale_\61dd"` name the same entry.
A different decoded name reports `unsupported` before replay.
Malformed escapes or decoded non-UTF-8 entry names also report `unsupported` before replay.

The request calling convention is `ccc`.
An attribute outside `nounwind`, `noundef`, `signext`, and `zeroext` reports `unsupported`.
Other module conventions and unknown definition prefix tokens report `unsupported` before native replay.

A module definition may omit its convention or name `ccc` or numeric `cc 0`.
The lane checks the complete prefix, so linkage and visibility cannot hide a different convention.
Internal or unknown linkage forms also remain unsupported.

The signature reader starts at the top-level `define` token.
Tabs, line breaks, and comments can separate the definition header tokens.
Comments do not supply entry names, parameter delimiters, or calling conventions.
The reader checks the original module text.

The actual argument types and result type must match the request.
A different argument count, a variadic entry, or a different result type reports `unsupported` before native replay.
The signature reader checks the supported scalar shape, not the complete LLVM interface or ABI.

The integer parameter attributes are `noundef`, `signext`, and `zeroext`.
Other parameter attributes report `unsupported` before driver creation.
The parameter reader uses lexical tokens, so local names and quoted names do not supply attributes.

The entry function admits `nounwind` directly or through referenced attribute groups.
Other entry keyword or string attributes report `unsupported` before driver creation.
The rule applies to both modules, both poison policies, and fresh or retained replay.

Attribute groups can appear before or after the entry definition.
The reader resolves referenced groups before replay.
Missing, duplicate, or malformed groups report `unsupported` before driver creation.
An unused, well-formed attribute group does not restrict entry admission.
Names, labels, comments, and metadata do not supply function attributes.
Other header clauses do not supply function attributes.
The reader checks attributes after a function alignment.

LLVM defines a normal return from a [`noreturn`](https://releases.llvm.org/21.1.0/docs/LangRef.html#function-attributes) function as undefined behavior.
A numeric result from that return does not establish a refinement refutation.

A referenced declaration uses the same function attribute profile.
The rule applies before or after the entry definition, including quoted and escaped callee names.
Declaration attributes can cross line breaks.
A new module item ends the declaration attribute list.
A COMDAT name starts a new module item, including a quoted name.
An unused, well-formed declaration does not restrict entry admission.

Quoted parameter names can contain commas and parentheses.
Those characters do not change the argument count.
The parameter reader stops at the closing parenthesis of the formal parameter list.
Calls in an inline body do not change the signature.

The native profile does not admit explicit `poison` or `undef` values.
Under `exclude` or `preserve-symbolic`, either value reports `unsupported` before driver creation.
This also applies to a literal used by `freeze`.
The retained module bytes keep the symbolic value, without numeric comparison samples.
Names, labels, quoted data, and comments do not supply symbolic values.

`nuw`, `nsw`, `exact`, `disjoint`, `nneg`, `samesign`, `nnan`, `ninf`, and `fast` report `unsupported` before native replay.
This applies under either poison policy and to either module, including retained replay.
The lane does not check the conditions that make these results poison.
Names, labels, quoted names, and comments do not supply these flags.

- [`or disjoint`](https://llvm.org/docs/LangRef.html#or-instruction) produces poison when the operands share a set bit.
- [`zext nneg`](https://lists.llvm.org/pipermail/llvm-commits/Week-of-Mon-20231016/1225446.html) produces poison for a negative input.
- [`icmp samesign`](https://lists.llvm.org/pipermail/llvm-commits/Week-of-Mon-20241014/1477988.html) produces poison when operand signs differ.

The [`nnan` flag](https://llvm.org/docs/LangRef.html#fast-math-flags) produces poison for NaN operands or results.
The `ninf` flag does the same for infinite operands or results.
`fast` includes both flags.
The lane does not establish finite input or result ranges, even for constant or guarded instructions.

The native profile rejects the `contract`, `nsz`, `arcp`, `reassoc`, and `afn` flags and `llvm.fmuladd.*` before driver creation.
Both modules, both poison policies, and fresh or retained replay use this rule.
`permitted_externals` cannot override the intrinsic refusal.
The rule also applies to exact constants and discarded results.

LLVM lets [`llvm.fmuladd`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-fmuladd-intrinsic) use fused or separate rounding.
The [`contract` flag](https://releases.llvm.org/21.1.0/docs/LangRef.html#fast-math-flags) lets the compiler combine multiplication and addition.
The [`nsz` flag](https://releases.llvm.org/21.1.0/docs/LangRef.html#fast-math-flags) lets LLVM ignore the sign of a zero operand or result.
This flag does not make negative zero poison.
The lane does not model these choices.
One native result does not establish a relation refutation.

The [`arcp` flag](https://releases.llvm.org/21.1.0/docs/LangRef.html#fast-math-flags) lets LLVM replace division with reciprocal multiplication.
The [`reassoc` flag](https://releases.llvm.org/21.1.0/docs/LangRef.html#fast-math-flags) lets LLVM change floating-point evaluation order.
The lane does not model intermediate rounding for these rewrites.

The [`afn` flag](https://releases.llvm.org/21.1.0/docs/LangRef.html#fast-math-flags) lets LLVM substitute approximate calculations for math functions, including square roots.
The lane does not model these approximate results.
Unflagged math calls use the admission rules below.

Names, labels, comments, metadata strings, and unused declarations do not supply a flag or intrinsic call.
Declaration and body admission ignore block comment text.
The rule preserves original module bytes and `all-u64-pairs`.
Unflagged arithmetic instructions use the admission rules below.
Unflagged `llvm.minnum` and `llvm.maxnum` keep their ordered zero results.
Admitted arithmetic instructions preserve evaluation order and exact numeric results.

Native replay admits `fadd`, `fsub`, and `fmul` only with two finite constant scalar operands.
The same rule applies to `fdiv` and `frem`, with a nonzero divisor.
Operands must use `float` or `double`.
NaN, infinite, variable, and vector operands report `unsupported` before driver creation.
Both signs of a zero divisor report `unsupported`.

`fneg`, `llvm.fabs`, and `llvm.copysign` preserve their bit-pattern rules and remain eligible for native replay.

Native replay admits `llvm.minnum.*`, `llvm.maxnum.*`, `llvm.minimum.*`, `llvm.maximum.*`, `llvm.minimumnum.*`, and `llvm.maximumnum.*` only with two constant non-NaN scalar operands.
The same check applies to base names without an overload suffix.
Operands must use `float` or `double`.
Decimal and hexadecimal constants, signed zeros, and infinities retain their exact numeric replay behavior.
NaN operands, variable operands, and vector overloads report `unsupported` before driver creation.

Native replay admits `llvm.floor.*`, `llvm.ceil.*`, `llvm.trunc.*`, `llvm.round.*`, `llvm.roundeven.*`, `llvm.rint.*`, and `llvm.nearbyint.*` only with one constant non-NaN scalar operand.
The operand must use `float` or `double`.
NaN, variable, vector, and other floating-point formats report `unsupported` before driver creation.
Signed zeros, infinities, and non-NaN constants retain their exact numeric results.
The same check applies to base names and overloaded names.
Both modules, both poison policies, and fresh or retained replay use this rule.

LLVM assumes the default nearest-even rounding mode for [`llvm.rint`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-rint-intrinsic) and [`llvm.nearbyint`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-nearbyint-intrinsic).
The lane does not add a custom floating-point environment model.

Native replay admits `llvm.canonicalize.*` only with one constant non-NaN scalar operand of type `float` or `double`.
The same check applies to the base name `llvm.canonicalize`.
NaN, variable, vector, and other floating-point formats report `unsupported` before driver creation.
Both modules, both poison policies, and fresh or retained replay use this rule.

The [canonicalization rule](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-canonicalize-intrinsic) conserves NaN payloads, subject to its stated exceptions.
Its NaN sign can differ under the [general NaN rule](https://releases.llvm.org/21.1.0/docs/LangRef.html#behavior-of-floating-point-nan-values).
One native NaN sign difference does not refute those permitted choices.

Native replay admits `llvm.fma.*` only with three finite constant scalar operands of type `float` or `double`.
The same check applies to the base name `llvm.fma`.
Finite calls preserve exact fused results, signed zeros, and overflow results.
NaN, infinite, variable, and vector operands report `unsupported` before driver creation.
The [LLVM FMA rule](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-fma-intrinsic) specifies one rounding step.
An invalid operation with infinite operands can produce NaN, even without a NaN input.

Native replay admits unflagged [`llvm.sqrt.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-sqrt-intrinsic) only with one nonnegative constant scalar operand of type `float` or `double`.
Positive infinity and both signed zeros remain eligible.
NaN, negative, variable, and vector operands report `unsupported` before driver creation.
The same rule applies to the base name `llvm.sqrt`.

Native replay admits [`llvm.exp.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-exp-intrinsic) and [`llvm.exp2.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-exp2-intrinsic) only with one constant non-NaN scalar operand.
The operand must use `float` or `double`.
Signed zeros, infinities, and finite negative operands remain eligible.

Native replay admits [`llvm.log.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-log-intrinsic), [`llvm.log2.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-log2-intrinsic), and [`llvm.log10.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-log10-intrinsic) only with one nonnegative constant scalar operand.
The operand must use `float` or `double`.
Both signed zeros and positive infinity remain eligible.
Negative logarithm operands can produce NaN without a NaN input.

NaN, variable, vector, and other floating-point formats report `unsupported` before driver creation.
For logarithms, negative operands also report `unsupported`.
Base names and overloaded names use the same checks.
Both modules, both poison policies, and fresh or retained replay use these checks.

Native replay admits [`llvm.sin.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-sin-intrinsic) and [`llvm.cos.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-cos-intrinsic) only with one finite constant scalar operand of type `float` or `double`.
Both signed zeros and finite negative operands remain eligible.
NaN, infinite, variable, vector, and other floating-point formats report `unsupported` before driver creation.
Infinite arguments can produce NaN without a NaN input.
Base names and overloaded names use the same checks.
Both modules, both poison policies, and fresh or retained replay use these checks.

Native replay admits [`llvm.pow.*`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-pow-intrinsic) only with two finite constant scalar operands of type `float` or `double`.
The base must be nonnegative, or the exponent must have no fractional part.
Negative bases with integer exponents remain eligible.
Both signed zeros are eligible bases.
Overflow and negative powers of zero can produce infinity.

Negative bases with fractional exponents can produce NaN from finite inputs.
NaN, infinite, variable, vector, and other floating-point formats report `unsupported` before driver creation.
Calls to the base name `llvm.pow` use the same checks.
Both modules, both poison policies, and fresh or retained replay use these checks.

Native replay reports `unsupported` for [`llvm.powi`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-powi-intrinsic) and its overloaded names, including constant operands.
LLVM leaves the multiplication order and rounding sequence unspecified.
Different allowed sequences can produce different finite results.
NaN results also follow the [general NaN rule](https://releases.llvm.org/21.1.0/docs/LangRef.html#behavior-of-floating-point-nan-values).
One native bit pattern therefore cannot refute the requested relation.

Both modules, both poison policies, and fresh or retained replay use this refusal.
`permitted_externals` cannot override it.

Native replay admits [`fptrunc`](https://releases.llvm.org/21.1.0/docs/LangRef.html#fptrunc-to-instruction) from `double` to `float` only with a constant non-NaN operand.
The same rule admits [`fpext`](https://releases.llvm.org/21.1.0/docs/LangRef.html#fpext-to-instruction) from `float` to `double`.
Signed zeros, infinities, and finite values keep their exact conversion results.
Truncation can round or overflow to infinity.
NaN, variable, vector, and other floating-point formats report `unsupported` before driver creation.

LLVM can select [different NaN signs and payloads](https://releases.llvm.org/21.1.0/docs/LangRef.html#behavior-of-floating-point-nan-values) for one floating-point result.
One native bit-pattern difference does not refute a refinement with those choices.
Both modules, both poison policies, and fresh or retained replay use these operand checks.
`permitted_externals` cannot override them.
The operand checks do not infer floating-point ranges for variable inputs.

Body-level `!range` metadata and `range(...)` call attributes report `unsupported` before driver creation.
This applies to call results and arguments under both poison policies and in either module.
Fresh and retained replay use the same rule.
`permitted_externals` cannot override this refusal.
The lane does not check or infer the constraints, even when sample values fit.

A referenced declaration with a return or parameter `range(...)` attribute also reports `unsupported` before driver creation.
This applies before or after the entry definition, including quoted and escaped callee names.
An unused declaration does not restrict replay.

LLVM defines poison for [out-of-range metadata values](https://llvm.org/docs/LangRef.html#range-metadata) and [range attribute violations](https://llvm.org/docs/LangRef.html#parameter-attributes).
Local names, labels, comments, and metadata strings do not supply a range constraint.
Unattached module metadata does not supply a body-level constraint.
The input domain remains `all-u64-pairs`.

The native profile rejects `nofpclass(...)` attributes before driver creation.
This applies to call results, call arguments, and referenced declarations in either module.
Both poison policies and retained replay use this rule.
The guard does not infer floating-point classes, even for constant values.

Names, labels, comments, metadata strings, and unused declarations do not supply a `nofpclass` constraint.
LLVM defines [poison for values in a prohibited floating-point class](https://llvm.org/docs/LangRef.html#parameter-attributes).

Native replay admits `shl`, `lshr`, and `ashr` only with a supported scalar integer type and a constant amount.
The amount must be a nonnegative decimal integer below the operand width.
Zero remains valid, including the `i1 false` amount.
Variable amounts and vector shifts report `unsupported` before driver creation.
This applies under both poison policies and to either module, including retained replay.
The lane does not infer bounds from other instructions.

LLVM returns [poison for an oversized shift](https://llvm.org/docs/LangRef.html#shl-instruction).
The rule does not change `all-u64-pairs`.

Native replay applies the same bound to scalar `llvm.sshl.sat` and `llvm.ushl.sat` calls, with or without an overload suffix.
The count must use the same supported integer type as the value.
The reader skips the first argument and checks the typed count, including supported parameter attributes.
Variable counts, constant expressions, and vector forms report `unsupported` before driver creation.
A later safe call does not hide an earlier unsafe call.
Both modules, both poison policies, and fresh or retained replay use this rule.

LLVM defines [signed](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-sshl-sat-intrinsics) and [unsigned](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-ushl-sat-intrinsics) saturating shift results as poison when the count reaches the bit width.
Saturation prevents arithmetic overflow, not an invalid shift count.
The rule preserves original module bytes and `all-u64-pairs`.

Native replay admits `udiv`, `sdiv`, `urem`, and `srem` only with a supported scalar integer type and a constant divisor.
The divisor must be a decimal integer that fits the operand width.
Unsigned operations reject zero.
Signed operations also reject the all-ones bit pattern, which represents `-1`.
This prevents signed-minimum overflow without a new input precondition.
Boolean `i1` constants follow the same bit-pattern rules.

Variable divisors, constant expressions, and vector operations report `unsupported` before driver creation.
Both modules and both poison policies follow the rule, including retained replay.
The lane does not infer divisor bounds from other instructions.
The rule preserves `all-u64-pairs` and original module bytes.
LLVM defines [division by zero and signed-minimum overflow](https://llvm.org/docs/LangRef.html#sdiv-instruction) as undefined behavior.

Native replay rejects `llvm.sdiv.fix.*`, `llvm.udiv.fix.*`, `llvm.smul.fix.*`, and `llvm.umul.fix.*`, including their `.sat` forms, before driver creation.
This applies to scalar and vector calls in either module, under both poison policies and fresh or retained replay.
`permitted_externals` cannot override this rule.
The lane does not check fixed-point bounds or select a rounding direction.
Even an exact constant call remains outside this fixed-point profile.

Local names, labels, comments, metadata strings, and unused declarations do not supply a call.
LLVM defines [undefined division by zero and unspecified rounding](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-sdiv-fix-intrinsics).
Its [saturating division](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-sdiv-fix-sat-intrinsics) also has undefined behavior for a zero divisor.
LLVM also defines [undefined multiplication overflow and unspecified rounding](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-smul-fix-intrinsics).
Saturating multiplication still has [unspecified rounding](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-smul-fix-sat-intrinsics) for inexact results.

`llvm.assume` in a function body reports `unsupported` before driver creation.
The rule applies to either module, both poison policies, and fresh or retained replay.
`permitted_externals` cannot override the refusal.
Native replay does not enforce the assumption over `all-u64-pairs`.
Unused declarations, names, labels, and comments do not supply an intrinsic call.
LLVM defines [undefined behavior if the assumption is false](https://llvm.org/docs/LangRef.html#llvm-assume-intrinsic).

`llvm.experimental.widenable.condition` reports `unsupported` before driver creation.
The rule applies to either module, both poison policies, and fresh or retained replay.
`permitted_externals` cannot override this refusal.
Calls with discarded results also remain outside this profile.

[LLVM lets a pass select either boolean](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-experimental-widenable-condition-intrinsic) when both choices keep the program correct and well-defined.
LLVM selects `true` by default.
Native replay does not check that condition or model the boolean choice.
A native numeric difference does not establish a relation refutation for this intrinsic.

Names, labels, comments, metadata strings, and unused declarations do not supply a call.
The rule preserves original module bytes, binding digests, and `all-u64-pairs`.

`llvm.allow.runtime.check` and `llvm.allow.ubsan.check` report `unsupported` before driver creation.
The rule covers both modules, both poison policies, and fresh or retained replay.
A name in `permitted_externals` cannot override this refusal.
This includes discarded call results and constant-false selections.

LLVM defines [runtime check](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-allow-runtime-check-intrinsic) and [UBSan check](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-allow-ubsan-check-intrinsic) policies through compiler options.
Both boolean results must keep the program correct and well-defined.
Native replay does not model those policies or check correctness under both results.
A numeric difference from one policy does not establish an independent relation refutation.

Unused declarations, local names, labels, comments, and metadata strings do not supply a call.
The rule preserves original module bytes, binding digests, and `all-u64-pairs`.

`llvm.readcyclecounter` and `llvm.readsteadycounter` report `unsupported` before driver creation.
This applies to both modules, both poison policies, and fresh or retained replay.
`permitted_externals` cannot admit these intrinsics.
Calls with discarded or unused results also remain outside this profile.
Unused declarations, names, labels, and comments do not supply a counter call.

LLVM defines [cycle counters](https://llvm.org/docs/LangRef.html#llvm-readcyclecounter-intrinsic) and [steady counters](https://llvm.org/docs/LangRef.html#llvm-readsteadycounter-intrinsic) with target-dependent behavior.
Native replay has no shared counter-state model for its separate processes.
An unsupported target can return zero, but this native profile still refuses the intrinsic.

`llvm.read_register.*`, `llvm.read_volatile_register.*`, and `llvm.write_register.*` report `unsupported` before driver creation.
Native replay has no shared register-state model for its separate processes.
The [LLVM register intrinsics](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-read-register-llvm-read-volatile-register-and-llvm-write-register-intrinsics) read or write the current value of a named machine register.
A volatile register read can produce side effects and a different value on each call.
Separate stack-pointer samples do not establish a relation refutation, even for identical module bytes.

The rule applies to either module, both poison policies, and fresh or retained replay.
`permitted_externals` cannot override the refusal.
Calls with discarded results remain outside this profile.
Unused declarations, names, labels, comments, and metadata strings do not supply a register call.
The rule preserves original module bytes, binding digests, and `all-u64-pairs`.

Native replay admits `llvm.abs`, `llvm.ctlz`, and `llvm.cttz` calls only with a constant false poison flag.
The same check applies to base names and overloaded names.
The accepted literals are `i1 false` and `i1 0`.
Any other flag reports `unsupported` before driver creation.
The rule applies to both modules, both poison policies, and fresh or retained replay.

`permitted_externals` cannot override this refusal.
The argument reader uses lexical tokens for nested operands, quoted names, and comments.
The lane does not infer a safe input range for a true poison flag.

LLVM defines [poison at signed minimum for `llvm.abs`](https://releases.llvm.org/18.1.4/docs/LangRef.html#llvm-abs-intrinsic).
It also defines poison at zero for [`llvm.ctlz`](https://releases.llvm.org/18.1.4/docs/LangRef.html#llvm-ctlz-intrinsic) and [`llvm.cttz`](https://releases.llvm.org/18.1.4/docs/LangRef.html#llvm-cttz-intrinsic).
These conditions apply when the poison flag is true.

Native replay admits `extractelement` and `insertelement` only for fixed-length vectors with a constant index.
The index must be a nonnegative decimal integer below the vector length.
It must fit its declared integer width.
Boolean `i1 false` and `i1 true` follow the same bounds.

Variable indices, computed indices, and scalable vectors report `unsupported` before driver creation.
The rule applies to both modules, both poison policies, and fresh or retained replay.
The lane does not infer index bounds from masks or other instructions.
The rule preserves `all-u64-pairs` and original module bytes.

LLVM defines poison for an out-of-range [`extractelement` index](https://www.llvm.org/docs/LangRef.html#extractelement-instruction) or [`insertelement` index](https://www.llvm.org/docs/LangRef.html#insertelement-instruction).

The native profile rejects `fptosi` and `fptoui` before driver creation.
Both scalar and vector forms report `unsupported`, under either poison policy and in either module.
Retained replay repeats the same admission check.
Even a constant or guarded conversion stays outside this profile.

The lane does not prove that every floating value fits the destination integer type.
LLVM defines poison for [signed conversions](https://llvm.org/docs/LangRef.html#fptosi-to-instruction) and [unsigned conversions](https://llvm.org/docs/LangRef.html#fptoui-to-instruction) when the result cannot fit.
NaN and infinite inputs also produce poison.
The rule preserves original module bytes and `all-u64-pairs`.
Names, labels, comments, and unused declarations do not supply a conversion instruction.

The native profile rejects `llvm.lround.*`, `llvm.llround.*`, `llvm.lrint.*`, and `llvm.llrint.*` before driver creation.
Both modules, both poison policies, and fresh or retained replay use this rule.
`permitted_externals` cannot override the refusal.
Even an in-range constant call stays outside this profile.

LLVM does not fix the integer result when the rounded value exceeds the result type.
It defines this result as equivalent to `freeze poison`, not immediate undefined behavior.
Native replay does not model this choice.
See the LLVM definitions for [`lround`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-lround-intrinsic), [`llround`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-llround-intrinsic), [`lrint`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-lrint-intrinsic), and [`llrint`](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-llrint-intrinsic).

The rule preserves original module bytes and `all-u64-pairs`.
Names, labels, comments, metadata strings, and unused declarations do not supply an intrinsic call.

The native profile also rejects `ptrtoint` before driver creation.
This includes scalar and vector conversions, constant expressions, null pointers, and integer-to-pointer round trips.
Both modules, both poison policies, and retained replay use the same rule.

LLVM [`ptrtoint`](https://llvm.org/docs/LangRef.html#ptrtoint-to-instruction) converts pointer representation bits to an integer.
Native replay compares separate processes without a shared pointer model.
Function addresses can differ between processes even when module bytes match.
`permitted_externals` cannot override this refusal.
The rule preserves original module bytes and `all-u64-pairs`.

`freeze` with an ordinary operand remains supported.
This guard does not establish general LLVM definedness.

This profile admits exactly one function definition per module.
The lexer counts top-level `define` tokens, not text inside comments, strings, or symbol names.
Tabs and line breaks do not hide extra function definitions.
`permitted_externals` does not change this definition limit.

Inline assembly and module assembly are outside this scalar profile.
Both forms report `unsupported` before driver creation, including retained replay.
`permitted_externals` cannot admit assembly.
The lexer does not treat `asm` in comments, strings, names, or labels as assembly.

Each module must declare exactly one top-level target triple and one data layout.
The declaration values must match the request.
Comments and quoted data do not supply declarations.
Repeated target declarations report `unsupported` before replay.
Tabs, line breaks, and trailing comments do not change the declaration values.

The declaration check decodes hexadecimal LLVM string escapes before comparison.
It preserves the original module bytes.
Malformed escapes and decoded strings outside UTF-8 report `unsupported` before replay.

The body checks include instructions after `{` on the definition line.
The same refusal rules apply to source modules, target modules, and retained replay.
The token checks ignore comments and quoted data, and match opcode words outside names and labels.
Tabs, line breaks, and type punctuation do not hide a restricted opcode.
An opcode can directly follow a label or precede a named type.
The word check is not a complete LLVM parser.

The memory rule also checks decoded LLVM intrinsic names.
LLVM `memcpy`, `memmove`, and `memset` intrinsics report `unsupported` before driver creation.
Overloaded and inline forms follow the same rule.
`permitted_externals` cannot override this memory restriction.

Masked and vector-predicated loads, stores, gathers, and scatters follow this rule.
Masked `expandload` and `compressstore` also report `unsupported` before driver creation.
The check includes `llvm.experimental.vp.strided.load` and `llvm.experimental.vp.strided.store`.
Plain, quoted, and hexadecimal symbol spellings follow the same rule.
The [LLVM Language Reference](https://llvm.org/docs/LangRef.html#masked-vector-load-and-store-intrinsics) defines these vector memory operations.

The memory-free profile rejects `atomicrmw`, `cmpxchg`, and `fence` before driver creation.
This rule also applies when `permitted_externals` lists the referenced global.

The profile rejects the `va_arg` instruction and the LLVM `va_start`, `va_copy`, and `va_end` intrinsics before driver creation.
Variadic argument state is outside the memory-free profile.
Plain, quoted, and escaped intrinsic names follow the same rule.
Unused declarations, local names, labels, and comments do not add variadic state operations.

`llvm.stacksave.*` and `llvm.stackrestore.*` report `unsupported` before driver creation.
Stack-state operations remain outside the memory-free profile.
The rule covers both modules, both poison policies, and fresh or retained replay.
A name in `permitted_externals` cannot override the refusal.
Unused declarations, local names, labels, comments, and metadata strings do not supply a stack-state operation.
LLVM defines [stack-save](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-stacksave-intrinsic) and [stack-restore](https://releases.llvm.org/21.1.0/docs/LangRef.html#llvm-stackrestore-intrinsic) as operations on the function stack.

The declaration lexer retains function bounds, including inline functions and aggregate prefix data.
The body checks stop before later declarations.
An unused intrinsic declaration does not add a body memory operation.
Integer-only intrinsics such as `llvm.bswap` and `llvm.vp.add` remain eligible for replay.

The profile reads UTF-8 LLVM text.
External permissions compare decoded symbol names.
Symbols such as `@abs`, `@"abs"`, and `@"a\62s"` share the permission name `abs`.
One lexical scan identifies opcode words and external references.
Invalid text, malformed name escapes, and non-UTF-8 symbol names report `unsupported` before replay.
The comparison does not change the retained module bytes.

A request may declare one `control` by name.
The caller supplies both modules, so the control is a declared pair and not an injected mutation.
That control must refute the pair for `pass`, and a pair that still agrees reports `fail`.
A discovered disagreement keeps the name `fail`.
So a declared control never hides a defect.

The report states its `obligation` in words.
An equivalence request reads `both directions`. A refinement request names its one direction.
An agreeing pair stays `unverified`, because no relation checker runs here.
The detail names the sample count, so a reader sees that 16 boundary pairs ran and not every u64 pair.
A refinement agreement also says that agreement does not establish a refinement.
A module that fails to build or link reports `unsupported` and names its first error line.
A process that hits the timeout or the storage limit names its stage.
The obligation and the binding both move when the relation or its direction changes.
A target module in bitcode reports `unsupported` because this profile reads textual IR only.
An equivalence request needs the `both` direction. A refinement request names one direction.
A body with a branch, a `phi`, a memory access, or an unpermitted external reports `unsupported` with the offending token.
A module triple or data layout that differs from its declaration reports `unsupported`.
A changed input domain, relation, direction, triple, argument list, result, attribute set, poison policy, or external set moves the binding digest.
The report retains the binding and both module identities.

An admitted pair then receives one executable replay.
Both modules compile through the recorded Clang at `-O2`, each against its own generated driver.
The drivers call the source and target entries that the request names.
They remain in `replay-source.c` and `replay-target.c`.
Each replay identity records the called entry and the driver digest.
The `renamed-entry.json` fixture uses distinct entry names.
Each driver runs 16 boundary input pairs: both words from `0`, `1`, `2^63`, and `2^64−1`.
Each side must return exactly 16 unsigned decimal output records within the u64 range.
Missing, extra, malformed, or out-of-range records report `harness_error`.
The replay retains the failed execution output and creates no comparison samples.
A declared control cannot turn an output error into a refutation.
A disagreement reports `fail` with the input pair and both results.
A process timeout reports `timeout`, and a storage stop reports `storage_limit`.
Neither becomes an agreement, and a full sample still stays `unverified`.
Full agreement reports `unverified`, because an execution sample never proves a universal relation.
The replay keeps both module digests, both binary digests, and every sample.

The lane runs no independent pair checker on this host.
A universal relation needs the Alive2 tool that [#124](https://github.com/brittonr/compiler-lab/issues/124) pins.

### Retained optimization pilot

`validate optimization-pilot` runs one retained optimization experiment over a producer's checked numerical graphs and emitted LLVM modules.
The profile is `optimization-pilot-v1`.
A refused pilot contract names its path.
The first producer is Noble's `ngraph-llvm-i64/0` lane from [Noble #107](https://github.com/OnixResearch/noble-lang/issues/107).
The experiment follows [#176](https://github.com/brittonr/compiler-lab/issues/176).

Build the pinned Alive2 and LLVM 21 tools as the [LLVM translation setup](formal-verification.md#llvm-translation-validation) shows.
The native stages need an x86_64 Linux host.
The explicit test skips on another host.
Then run the frozen contract against a producer bundle:

```sh
./target/debug/compiler-lab validate optimization-pilot \
  --contract src/validation/optimization_pilot/noble-i64.json \
  --bundle tests/fixtures/optimization-pilot/noble/bundle.json \
  --alive-tv .tools/llvm-translation/bin/alive-tv \
  --opt .tools/llvm-translation/bin/opt \
  --llc .tools/llvm-translation/bin/llc \
  --clang .tools/llvm-translation/bin/clang \
  --out runs/optimization-pilot
./target/debug/compiler-lab validate optimization-pilot \
  --replay runs/optimization-pilot \
  --alive-tv .tools/llvm-translation/bin/alive-tv \
  --opt .tools/llvm-translation/bin/opt \
  --llc .tools/llvm-translation/bin/llc \
  --clang .tools/llvm-translation/bin/clang \
  --out runs/optimization-pilot-replay
```

The fixture bundle is a verbatim copy of the Noble lane. Its `provenance.json` names the Noble commit and every file digest.
A Noble checkout can supply its own `verification/llvm-lowering/bundle.json` instead.

The contract freezes these terms before the pilot reads a candidate:

- The SHA-256 digest of each original graph text.
- The producer bundle schema, lowering profile, and semantic, certificate, and lowering revisions.
- The two-`i64`-to-`i64` interface, the exact `define` line, the `ccc` convention, the `all-u64-pairs` domain, and the excluded poison inputs.
- The target triple, data layout, and CPU.
- The exact LLVM release of every tool, the `opt` pipeline, the `llc` flags, the harness flags, and the SMT timeout.
- The workload: the 16 standard `llvm-pair` boundary pairs first, then fixed interior pairs.
- The kernel measurement: warmups, samples, and repetitions.
- The evidence policy, the decision rule, and the controls with their expected outcomes.

A changed bundle schema, revision, target, interface, pair request, or original graph refuses the whole run as `unsupported`.
A data layout that the pinned Clang does not report for the frozen triple also refuses the run.
The original graphs must be `authored` subjects.
An extracted, captured, or Nickel-authored graph needs a source-to-graph edge, which this profile does not check, so it refuses.
The pilot never edits producer bytes. It retains every producer file under `retained/bundle/` and binds each file by SHA-256.
The producer's own identities are not cryptographic, so they bind nothing alone.

Each candidate pairs an original graph with a candidate graph, a certificate, and a candidate module.
An identity candidate pairs each original graph with itself, its own module, and the empty derivation.
It is the quality baseline. The producer candidate is the bundle's certified pair.
Controls change one input of a candidate or of the bundle. Each control names its expected outcome in the contract.

The report keeps five claim edges.
Each edge has a `semantic` check, a `concrete` check, and a summary `status`.

| Edge | Semantic check | Concrete check |
| --- | --- | --- |
| `graph-rewrite` | The independent compiler-lab replay of `ngraph-cert/0` `fold-add-constants` steps | Graph evaluation on the workload |
| `graph-to-llvm-lowering` | The producer's validator and Lean claim, consumed only for the exact graph and module bytes it names | Unoptimized native execution against the graph |
| `llvm-pair` | Pinned Alive2 in both directions | The `llvm-pair` lane's 16 boundary samples |
| `llvm-optimisation` | Pinned Alive2 from each module to its `opt` output | Optimized against unoptimized native execution |
| `native-artifact` | None. Code generation stays trusted | Optimized native execution against the graph |

The `graph-to-llvm-lowering`, `llvm-optimisation`, and `native-artifact` edges exist for the baseline and the candidate.
Edge names follow the producer bundle's stage names.

A status is `semantic-validation`, `concrete-agreement`, `refuted`, `unknown`, `unsupported`, `timeout`, or `not-run`.
A refutation from either check gives `refuted`.
Otherwise a semantic validation gives `semantic-validation`, and concrete agreement alone gives `concrete-agreement`.
A timeout, an unsupported input, an absent checker, or a producer refusal never inherits another edge's result.

An incomplete Alive2 capture leaves the semantic check `unknown`, without a proof or a refutation.
The one-MiB bound applies to each pipe. A complete capture at the bound remains eligible.
Native samples cannot replace incomplete verifier evidence.

Invalid bytes or unknown encoding in either Alive2 stream also leave the semantic check `unknown`.
Such evidence cannot establish a proof or refutation.
Genuine UTF-8 replacement characters remain eligible, and command archives retain the raw process evidence.

A signaled checker cannot establish a proof or refutation.
Without an exit code, its Alive2 verdict stays `unproved` and the semantic status stays `unknown`.
The process record keeps its signal and any native resource outcome.

The frozen policy names the class that each edge needs.
The Noble contract needs `semantic-validation` on every edge except `native-artifact`, which needs `concrete-agreement`.
A candidate is eligible only when every baseline and candidate edge meets its requirement.
Agreement on every native sample cannot replace an absent graph-to-LLVM claim or an absent LLVM relation.

An Alive2 refutation retains its concrete inputs. Both exact modules then execute at those inputs through pinned Clang at `-O0`.
The witness is `reproduced` when the native values differ and `not-reproduced` when they agree.
A poison refutation, such as an added `nsw` flag, stays `not-reproduced`, because native code wraps.

The pilot submits each module pair to `validate llvm-pair` in a separate process, with the pinned Clang first on `PATH`.
It rejects lane evidence from a different Clang.

The Noble contract declares these controls:

| Control | Changed input | Refusing evidence |
| --- | --- | --- |
| `changed-arithmetic`, `changed-output` | One candidate module instruction or return | Alive2 refutation and boundary disagreement |
| `boundary-agreement` | A product term that is zero at every boundary word | Alive2 refutation, while all 16 boundary samples agree |
| `withheld-llvm-relation` | The pair checker does not run | A missing LLVM relation, while every sample agrees |
| `missing-graph-correspondence` | The producer's substituted-module control | A producer validator refusal, while Alive2 and every sample agree |
| `reversed-subtraction` | The producer's operand-swapped control | Alive2 refutation and boundary disagreement |
| `overflow-flag-nsw`, `overflow-flag-nuw` | The producer's flag controls | Alive2 poison refutation that native code cannot reproduce |
| `changed-triple`, `changed-data-layout`, `changed-abi` | The producer's target and attribute controls | Interface and lane admission |
| `changed-graph-arithmetic`, `changed-graph-output` | One candidate graph line | Certificate replay and graph evaluation |
| `malformed-certificate`, `substituted-certificate-claim`, `substituted-certificate-endpoint`, `stale-certificate-revision` | The certificate | Certificate replay |
| `stale-model-revision`, `changed-bundle-target`, `stale-graph-identity` | The bundle or one frozen graph | Admission |

Every built side compiles through the frozen `opt` pipeline and `llc` flags.
One shared harness object, compiled once, calls the function over the workload.
The runner prints each value, then batch timing samples under the `optimization-pilot-kernel-batch-v1` protocol.
The report retains each function's exact machine code, its SHA-256 digest, and its byte count.
Each side records one settings digest over tool identities, flags, harness, workload, and measurement terms.
A settings mismatch reports `incomparable`.

Identical machine code reports `identical-machine-code`, whatever the timing samples show.
Different code reports `faster-in-every-sample` or `slower-in-every-sample` only when the sample ranges separate.
Otherwise it reports `overlapping`.
The identity candidates show the timing spread between two runs of identical code.

The decision rule continues only for an eligible nonidentity candidate with different machine code and separated faster samples.
Every other result reports `stop`. A correct candidate with identical code is a useful correctness result, not a speedup.
Coverage and cost totals count every subject and every attempted candidate, including refused candidates and controls.
The Noble bundle records no proposal cost, so the report keeps that cost `null`.

`--replay <RUN>` checks every retained file against `retained/manifest.json` and refuses a changed file.
It reruns every check and build from the retained files, without the producer.
It compares claim statuses, eligibility, control results, artifact identities, and the decision.
Timing samples are fresh measurements.
A checker timeout depends on host resources.
A replay that reaches a different checker result reports that difference and does not pass.

`stage_report` lists every edge of each producer pair in stage order, for retention beside the producer's own stages.
`trust_boundaries` and `producer_gaps` name what the pilot does not check.
The producer's lowering claim is consumed, not rechecked.
The certificate replay and the fold rule are trusted compiler-lab code.
Alive2, code generation, the linker, and the host stay trusted.
A timing result applies to one host only.
An absent tool reports `unavailable`. The command does not substitute another tool.

## Targets

| Mode | Evidence and needs |
| --- | --- |
| `compile-only` | Artifact and compiler output only |
| `native` | Direct host execution. Set `--target` to the host triple |
| `wasmtime` | Explicit Cranelift and Winch execution |
| `emulator` | External `--runner` and runner arguments |
| `ssh` | Dedicated `--endpoint` with `--isolated-endpoint` |

```sh
nix develop .#validation --command ./target/debug/compiler-lab validate target \
  --toolchain nightly-2026-10-19 \
  --target wasm32-unknown-unknown --mode wasmtime --out runs/validation-wasm
```

Prepare the target sysroot and runner first.
`--sysroot` and `--linker` select explicit artifacts.
An absent mode rejects its own options before the run starts.
For example, `--runner` needs `--mode emulator` and `--endpoint` needs `--mode ssh`.
Each `--runner-arg` supplies one argument.
Emulator mode needs exactly one argument equal to `{binary}`.
A missing or repeated `{binary}` argument is an invalid argument with exit `2`.
SSH mode rejects shared endpoints.
An absent or unsafe endpoint is an invalid argument with exit `2`.

`--ssh`, `--scp`, `--ssh-arg`, and `--scp-arg` select transport tools and arguments.
Do not supply a remote command through `--ssh-arg`.
Reports bind sysroot, linker, runner, target, architecture, operating system, and artifact hashes.
Compilation alone does not prove target execution.
Emulator and runtime evidence do not establish native hardware behavior.
A target detail and each observation detail end with one full stop.
A target pass names its stages.

## Isabelle session

The `validation/isabelle_session/run.py` script runs the extracted Isabelle Wasm interpreter on the retained scalar module.
It is opt-in and needs the pinned Isabelle heap, the extracted interpreter, and the module bytes.
The script reports `unavailable` when a pinned tool is absent.
It records wall time, peak memory, the exact command, and the outcome for each input.
The run agrees with the Coq lane for the same module.
The session enables `quick_and_dirty`, so the build does not check the soundness proofs soundly.
The module uses only integer instructions.
Float, SIMD, and host-call facilities are unused and named as such.
The extracted OCaml, the reference parser, OCaml and Zarith, the AFP sessions, and Nix form the trust boundary.

## x4c shift cohort

`validation/x4c/run.py` runs the pinned x4c shift tests against the hand-derived bitmap model.
The tree pins `89b725c`, and the tool is built by `nix/setup-x4c.py`.
The run records the cohort output, the oracle values, and one mutant control.
It also runs the full pinned upstream suite, which needs the debug sidecar library.
A coverage map binds each acceptance category to named upstream tests and checks that each one is listed.
A small harness crate runs four packet cases against a header-add pipeline.
It records an accepted packet, a table miss, and a removed entry against the model.
A truncated packet panics inside the runtime instead of dropping, and the receipt retains that finding.
A second mutant changes the P4 addition to xor, and the packet case rejects the changed output.
The mutant changes the expected shift and must fail the pipeline comparison.
A front-end control accepts an example program and rejects a malformed lexer fixture.
The run reports `unavailable` when the tree or tool is absent.
Passing does not imply full P4, P4 Runtime, or hardware forwarding.

## Soteria law checks

`validation/soteria/run.py` runs the pinned iddqd law suite under Soteria.
The tree pins `a794b0a`, and the Soteria install comes from `cargo soteria setup`.
The runner wraps the pinned clang so the wrapper loads its own LLVM library.
One library proof and 12 named law proofs complete with symbolic branches.
The runner requires the library proof name and all 12 law names.
It checks `params.rs` for sequence depth 3, TriHashMap depth 2, and key domain 2.
It freezes the seven harness files by a combined SHA-256 digest.
A changed harness or bounds records `configuration_changed`.
The receipt records the bounds digest and the Soteria binary digest.
A missing name, a skipped test, or fewer proofs records `partial`.
An unsupported-feature marker records `unsupported`.
A resource-exhaustion marker records `exhausted`.
Only a complete run with a rejected negative control returns `pass`.
Atomic intrinsics run as sequential code, so concurrent behaviour is not modeled.
The laws are bounded symbolic checks, not a universal collection proof.
A negative control changes one expected value and must fail its assertion.
Its replay is the same filtered command on one deterministic branch, so no model or generator call is needed.
The receipt discloses single-leaf coverage, the lawful Hash in the Ord arm, omitted Drop and leak behaviour, and limited overwrite unwind coverage.
The runner reports `unavailable` when the tree, the Soteria install, or the clang paths are absent.
A `--timeout-s` budget turns an overrun into a distinct `timeout` outcome.
The receipt records a `retain-current` decision and the measured wall times.
The receipt also records a concrete iddqd library-test baseline.
That baseline covers seven library tests and is not a same-case comparison.
The receipt names those tests.
The baseline records a package-clean build and a warm test run.
A same-case Miri or ASan comparison is unavailable because the laws use symbolic nondeterminism.

## egglog expression pilot

`validation/egglog/run.py` runs the pinned egglog over a small corpus of loop-free wrapping-u64 expressions.
It applies eleven conservative identities, saturates for five iterations, and extracts the cheapest term.
The extracted terms are compared with the original expressions on 25 inputs, including boundary values.
Each extracted term also becomes a two-i64 LLVM function.
`validate llvm-pair` checks that function against the source with the pinned Alive2 checker.
The request uses the all-u64-pairs equivalence relation in both directions.
The lane also records identity and deterministic greedy-rewriting baselines on the same cases.
Greedy rewriting reaches the same or smaller node counts, and both baselines match the model on every input.
A wrong rule `(And x (Num 1)) -> x` extracts a wrong term.
The input comparison and the Alive2 pair both reject that control.
`lli` returns the modeled value on every input for each sound module.
Shift counts wrap to zero above the word width, and the emitted module guards that case with a select.
The run records the rules, the iterations, the cases, the extracted terms, the comparisons, and the pair results.
Build the debug crate first, and point `--alive-tv` at the pinned checker:

```sh
python3 validation/egglog/run.py
```

E-graph equality and extraction cost do not prove machine semantics.
The expression-to-LLVM emission remains trusted.

## egglog over a Noble graph

`validation/egglog_noble/run.py` runs the pinned egglog over the retained Noble `foldable`, `subtractive`, and `wrapping` graphs.
The frozen rule folds constant additions.
The `foldable` graph changes, and the other two graphs stay unchanged.
The extracted `foldable` graph must match the producer's certified `foldable-rewritten` graph.
`validate llvm-pair` checks each original and extracted pair with the pinned Alive2 checker under the all-u64-pairs relation.

The identity control keeps the original graph.
A changed source constant does not match the certified graph.

The wrong-fold control replaces constant addition with subtraction. The pair command must exit with code 1.
Its report must record `outcome: fail` and `checker.outcome: refuted`.
A concrete disagreement without a checker verdict does not satisfy the control. Neither does a missing report, an invalid report, or a timeout.

`controls.wrong-fold.refuted` records the decision. Its `pair` entry keeps the exit code, report status, pair outcome, checker outcome, and diagnostic.
The run records each source, the certified graph, the rules, the extracted terms, the pair results, and the controls.
The producer's graph-to-LLVM lowering stays trusted.
The rule covers non-overflowing i64 constants only.

```sh
python3 validation/egglog_noble/run.py
```

## egglog over a Case

`validation/egglog_case/run.py` rewrites a schema-1 mixed scalar case.
The bridge cancels one xor pair and emits the shorter case JSON.
The existing `clif` lane replays the original and the rewritten case.
The model expected words and the lane observations must match.
The identity control keeps the original two steps.
A wrong rule changes the expected words.
Schema 2 stays out of scope, because its checksum changes with the step count.
The bridge accepts mixed scalar steps only.

```sh
python3 validation/egglog_case/run.py
```

## egglog reduction

`validation/egglog_reduce/run.py` reduces a four-step schema-1 case to no steps.
The predicate is the final model output on every input.
The `clif` replay keeps the same expected words and observations.
The odd control removes two steps.
A wrong rule changes the predicate.
This experiment does not reduce a compiler failure.
A compiler-failure reduction needs a retained failure bundle.

```sh
python3 validation/egglog_reduce/run.py
```

## Snapshots

Capture runs need an installed dated nightly.
The stable default cannot pass `-Z` flags, and the command then reports `unsupported`.
The `detail` field keeps the compiler message.
A snapshot detail ends with one full stop.
A capture and a diff name their counts in `detail`.

```sh
./target/debug/compiler-lab validate snapshots \
  --toolchain nightly-2026-10-19 --out runs/snapshot-mir \
  capture --source src/validation/mir_fixtures/drop_order.rs

./target/debug/compiler-lab validate snapshots --out runs/snapshot-charon \
  capture --producer charon --charon bin/charon \
  --source src/validation/mir_fixtures/drop_order.rs
```

Prepare the selected binaries before use.
MIR uses `-Zunpretty=mir`.
Charon reads pinned LLBC JSON and accepts only Charon `0.1.x` encodes.
Snapshots retain schema, source BLAKE3, and producer identity.
Charon records `charon_version`.

MIR replaces absolute source paths with `<source>`.
Charon retains local crate functions and masks numeric item IDs and source locations.
These values can change after unrelated function additions.

Verus capture uses `--no-verify` and reads one VIR stage:

```sh
./target/debug/compiler-lab validate snapshots --out runs/snapshot-verus \
  capture --producer verus --verus bin/verus --vir-stage vir --source probe.rs
```

Supply your own Verus `probe.rs`.
An absent stage returns `unverified`.
`--vstd` retains the standard library.
Otherwise, capture adds `--no-vstd`.

Verus masks source spans and rustc local IDs.
Capture does not establish proof acceptance.
See [proof workflows](proof-workflows.md) for Verus setup and proof operations.

`snapshots diff --before path --after path` compares retained snapshots by function.
`churn --corpus path --before-charon path --after-charon path` captures one corpus through two Charon binaries.
`churn-verus` uses `--before-verus`, `--after-verus`, and one `--vir-stage` instead.

| Stage | Source form |
| --- | --- |
| `vir` | Plain VIR and the default |
| `simple` | VIR before simplification |
| `poly` | Polymorphized VIR |
| `sst` | The SST form used by verification condition generation |

A stage selects matching `.vir` files by their `-simple`, `-poly`, or `-sst` suffix.
Place `--out` before the action.
Supply your own corpus and pinned tools.
An absent, unreadable, or malformed manifest is an invalid input, and the error names its path.
Both churn modes report every unstable function and retain the first difference.

Unknown fields and unsupported schema versions fail the command.
`diff` reports added, removed, and changed functions, with each changed function's first different line.
A valid diff exits `0` even when snapshots differ.
IR differences are evidence, not failure or proof.

## Tools and shells

```sh
./target/debug/compiler-lab validate tools --charon bin/charon --out runs/tools
```

The command probes all reused tools, not only the explicit Charon path.
It probes Charon, Eurydice, Aeneas, Scylla, Verus, Lean, Lake, and Z3 binaries, plus the Vermilion checkout directory.
Use corresponding lowercase options to select paths.
Binary options otherwise search PATH.
An explicit path that is not a regular file says so in its tool entry.
Reports retain resolved paths, BLAKE3 hashes, versions, and exact missing-tool errors.

Missing tools produce `unavailable` and exit 1.
A failed version probe preserves binary availability and records its error.
A binary that cannot start reads as absent.
A refused snapshot, provenance, corpus, or revisions run keeps its cause in `detail`.
A regression bundle with no recognized record names its path.
A report with no cause keeps no `detail` field, and it never holds an empty string.
A Terrane timeout names the millisecond bound that the caller set.
A target run names its first failing stage at the top level.
A refusal names the argument path that the caller supplied.
A repair report mirrors its cause at the top level.
A memory report mirrors its error and names the setup record.
A synthesis report names its first failing observation at the top level.
A bundle refusal names the bundle and its outcome.
A build-system and an oracle-matrix refusal name their adapter or path.
A pipeline and a source-fuzz report carry their first cause in detail.
A pipeline refusal detail ends with one full stop.
A matrix and a blocked MIR run carry their cause, and a blocked check names its prerequisite.
The MIR dump probe carries the filter that the caller set.
A snapshot on a compiler without unstable flags reports unsupported.
A matrix detail names its first failing check.
A closed output pipe is not a run failure, and the verdict lines stay quiet.
Every verdict line of coverage, guided, benchmark, reduce, lab, self-test, and build-system corpus uses that rule.
A diagnostic line on stderr follows the same rule.
A build-system refusal names the setup path, tool, or source that failed.
An invalid native case is an argument error at exit 2.
An assembly-proof refusal names the target, address, or bound that failed.
A binary-proof refusal names the escaping source or the control that failed.
A RISC-V capture refusal names the mode, address, bound, or range that failed.
An LLVM-lane refusal names the schema, kind, profile, probe, or output that failed.
A hardware refusal names the role, signedness, overflow rule, order count, or shape that failed.
A receipt field refusal names the stored value and the expected value.
A hardware manifest refusal names both values.
A Verus-artifact refusal names the compiler, target, or stderr line that failed.
An RTL-protocol refusal names the checked bound and the retained counterexample path.
An RTL-protocol check shallower than the declared bound is unverified, and the verdict line names the report outcome.
An RTL-equivalence pass names the simulation inputs and the equivalence proof.
An RTL-synthesis pass names its stages, and the unsupported metrics stay named.
An isolation pass and refusal name the cases and the part that differs.
A revisions pass names the revision count and the cache protocol check.
A refused sequence schema names both values.
A MIR report names its outcome, and a refused flag probe names the flags.
A cache-protocol pass names its cases and generated states.
A conformance report names its outcome, and the detail names the fixture runs.
A matrix report names its outcome, and a refused child check names its own.
A matrix pass names its selected checks and backends.
A repair-protocol pass names its acceptance cases.
A repair-protocol refusal ends with one full stop.
A semantic search with an unresolved location stays unverified.
A comparison with no admitted candidate record stays unverified.
A source-fuzz campaign pass names its trials and its eligible screens.
A source-fuzz replay pass names the trial, the seed, and the failure kind.
The self-test report names its outcome beside its results.
A campaign report names its outcome beside its case counts.
A single-case campaign pass names the case without a count phrase.
A guided report names its outcome beside its case counts.
A reduction report names its outcome beside its status text.
A corpus report names its outcome, and a stopped corpus names the failing project.
A single-project corpus pass names the project without a count phrase.
A corpus refusal detail ends with one full stop.
A refused corpus manifest schema names both values.
A refused corpus project name names the value.
A corpus identity refusal names both digests.
A refused relative path names the path or says it is empty.
A corpus path refusal names the path.
A corpus text refusal names the project or edit.
A refused git source names the URL or revision.
A refused dependency edit names its path and match count.
A git source without --allow-git stops at exit 2.
A regression predicate report names its outcome beside its observation.
A stored assertion diagnostic keeps its source indentation and still matches the observed message.
A lifecycle pass names its case count beside its outcome.
A shared RTL parameter reaches the tools without padding, and a parameter that no module declares is a harness error.
A padded module name reaches the lane trimmed, and an empty one refuses.
A padded tool program name reaches the lane trimmed.
A repeated conformance fixture name refuses before any run.
A hardware request with a narrower claim set names the contract claim that it skips.
A rejected receipt claim stays visible even when the request does not require it.
A joined hardware refusal holds one period between its sentences.
A benchmark pass names its row count beside its outcome.
A benchmark selection with no row stays unverified.
A failing benchmark names its first failing row, and each row prints the snake_case outcome name.
An incompatible benchmark baseline joins its reasons as separate sentences.
A synthesis parameter reaches the netlist simulation, so the retained netlist holds no parameter override.
A guided case line matches every count to its noun.
A campaign case line names the first failure, or the first unresolved outcome if no backend fails.
A MIR source preparation failure keeps its own outcome rather than a bare fail.
A refused Terrane runtime keeps the cause that its evidence recorded.
A passing corpus names the project count that passed.
A refused tool keeps a message, so its line never ends with a colon.
A teacher corpus names its record count, and its outcome uses the shared vocabulary.
A refused native command names its exit state or its signal.
A proof stage names its process status, and it never shows a Rust debug name.
A campaign counts an unresolved case apart, and it exits successfully only on a pass.
A replay line uses the same case verdict as the campaign.
A passing native candidate names the comparison count that agreed.
A repeated RTL or harness input names its path rather than judging a broken closure.
A shallow protocol bound stays unverified, and only a rejected safety property fails.
A refused build-system command names its status and its exit state.
A failed guided trial names its first observation outcome.
A storage stop names its cause without the internal bracket, and the report always holds a detail.
The detail names the storage budget cause.
A comparison bundle without its report names the absent report path.
A baseline comparison failure ends with one full stop.
A baseline mismatch names both values.
An unsupported baseline names its path and both values.
A repeated baseline workload names its key.
A benchmark failure detail ends with one full stop.
A one-cycle bound reads as one cycle.
A reproduced counterexample names its retained file.
A closure binding refusal names both digests.
A retained file digest refusal names both digests.
A request with no candidate names the empty selection.
The synthesis lane names the same empty selection.
A compilation mismatch names both identities.
A coverage detail ends with a full stop.
A declared control detail ends with a full stop.
A benchmark, lifecycle, or corpus pass detail ends with a full stop.
A Kani and tool inventory detail ends with a full stop, and the absent tool names join with "and".
A dataset, native candidate, frontier, and netlist mismatch detail ends with a full stop.
The self-test line prints its outcome name and the report keeps a detail.
A refused native command ends its detail with a full stop.
A proof lane error detail ends with one full stop.
A debugger, isolation, native artifact, and source fetch detail ends with one full stop, and a stop inside a closing bracket stays alone.
A provenance detail ends with one full stop.
A regression predicate report names its verdict in the detail.
A regression bundle detail ends with one full stop.
A joined hardware refusal ends with one full stop.
A hardware claim reason ends with one full stop.
A refused hardware manifest names its path.
A structurally invalid receipt reads as invalid in inspection.
A coverage gap and an admission reason end with one full stop.
A MIR capability, revision row, and RISC-V result detail end with one full stop.
A builtin conformance pass names its fixtures and ends its refusal with a stop.
An RTL equivalence observation detail ends with one full stop.
An RTL synthesis observation detail does the same.
A joined protocol refusal keeps one period between reasons and at the end.
A protocol property reason and detail end with one full stop.
An absent comparison candidate reads as its own sentence.
A bundle without its netlist names its outcome and the cause.
A frozen contract mismatch names its differing fields.
A refused comparability key names the digest that the baseline holds.
A comparison reason ends with one full stop.
A replay report and each executed bundle report name their outcome and verdict. The detail identifies the selected cause.
A campaign result names the same three fields.
A guided trial names its outcome.
A blocked LLVM translation lane names its cause, and a shared cause appears once.
A capability matrix names an absent program without the lane prefix.
A benchmark comparison of two cache modes is incompatible, and its detail reads as sentences.
A comparison of two compiler-path or backend selections is incompatible too.
A benchmark whose rows share one failure kind keeps that name at the top level.
A benchmark row with no cause keeps no detail field.
A proof source refusal names the resolved path that it needs.
A missing RISC-V proof library reports unavailable.
A Terrane timeout keeps its bound, its recorded cause, and one advice sentence apart.
A replay or reduction bundle that is an existing file refuses as a non-directory.
A semantic case path that is not a file refuses before the read.
A formal transition contract that is not a file refuses by its role.
An RTL equivalence source that is not a file refuses by its role.
A self-test manifest that is not a file refuses with the supplied path.
Each isolation case follows the same rule.
A regression record that does not decode reports `harness_error`, and the detail names the record.
A malformed regression case program names its path.
An unreadable or malformed lab record names its path in the refusal.
A checkout directory without entries reads as absent.

The development shell provides Icarus, Verilator, Yosys, and sv2v from the pinned nixpkgs.
The `rtl-equivalence` route uses Yosys for all-input equivalence and Icarus for simulation.
The report keeps each candidate observation, and `detail` names the first cause.

The [validation shell](../nix/validation.nix) pins `nightly-2026-10-19` with rust-src, Miri, cg-clif preview, and `wasm32-unknown-unknown`.
It also supplies Python and cargo-bisect-rustc.
Use `nix develop .#validation --command` before commands that need these tools.
Optional LLDB, daemon, checkout, proof, emulator, and remote tools need separate setup.
See [development](development.md) and [formal verification](formal-verification.md) for these prerequisites.

```sh
nix build .#validation-toolchain
nix build .#checks.aarch64-darwin.validation --no-link --print-out-paths
nix build .#checks.aarch64-linux.validation --no-link --print-out-paths
nix build .#checks.aarch64-linux.debugger --no-link --print-out-paths
nix build .#checks.aarch64-linux.validation-gcc --no-link --print-out-paths
```

Select checks for your native platform or a configured builder.
Validation runs revisions, MIR, two conformance fixtures, the built-in corpus, and Wasmtime.
Linux debugger checks use the native Linux sandbox.
Linux validation-gcc runs every matrix check through cg-gcc.

The flake exposes `checks.<system>.lifecycle`, `checks.<system>.cache-protocol`, and `checks.<system>.repair-protocol` for installed CLI checks.
Run installed isolation controls outside the Nix build sandbox.

## Check guarded tensor rewrites

The [tensor rewrite driver](../validation/shape_guarded_tensor_rewrites/run.py) checks two rules for bounded matrices of wrapping `u32` words.
Use Python 3 and a native C11 compiler. Select the compiler with `--cc` if necessary.

```sh
TENSOR_RUN="$(mktemp -d)"
python3 validation/shape_guarded_tensor_rewrites/run.py --out "$TENSOR_RUN/check"
```

Read `report.json` for the source and extracted plans, index checks, costs, and outcomes.
The driver compares every logical result and physical output word, including padding.
A plan receives a cost result only after its output matches the independent reference.

## Generate and compare floating-point cases

The [floating-point lane](../validation/floating_point_cases/run.py) generates a separate case format with exact binary32 or binary64 words. It does not change integer cases.
Build the oracle from the hash-checked SoftFloat 3e archive. Select `--native` to build the strict C candidate too.

```sh
FP_RUN="$(mktemp -d)"
python3 -m validation.floating_point_cases.run build \
  --archive path/to/SoftFloat-3e.zip --native --out "$FP_RUN/build"
python3 -m validation.floating_point_cases.run generate \
  --width 32 --policy add --seed 7 --size 18 --out "$FP_RUN/case.json"
python3 -m validation.floating_point_cases.run run --case "$FP_RUN/case.json" \
  --build "$FP_RUN/build" --backend wasmi --tools .tools/wasm-fuzz/bin --out "$FP_RUN/run"
```

Wasm needs the pinned `wasm-tools` and selected engine. Use the installed tools from [the setup recipe](../nix/setup-wasm-fuzz.py).
The report keeps the raw words and the exact or allowed-NaN comparison policy. Scalar Wasm does not supply a fused operation.
Use `replay --bundle` to check retained bytes and `reduce --bundle` to preserve a reproducible mismatch. Each command needs a new `--out` path.

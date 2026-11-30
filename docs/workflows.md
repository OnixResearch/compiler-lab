# Compiler comparison workflows

[Documentation index](index.md) · [Setup](getting-started.md) · [Results](results.md).

Use these workflows to compare compilers, preserve cases, reproduce failures, and reduce supported defects.
Run commands from the repository root after `cargo build --locked`.
Every explicit output directory must be new.

## Contents

- [Compare compiler results](#compare-compiler-results).
- [Select optional Rust backends](#select-optional-rust-backends).
- [Swift and Kotlin](#swift-and-kotlin).
- [Lean kernel and compiler comparison](#lean-kernel-and-compiler-comparison).
- [Dataset export and native candidates](#dataset-export-and-native-candidates).
- [Check scalar domain contracts](#check-scalar-domain-contracts).
- [Generate and replay a case](#generate-and-replay-a-case).
- [Vary the operation set](#vary-the-operation-set).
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
Use `native` for Rust, C, C++, and Zig. Use `all` for every compiler and runtime lane.


<!-- ste-disable paragraph-length sentence-length -->
| Lane | Reference | Candidates |
| --- | --- | --- |
| `clif` | Cranelift interpreter, checked against the integer model | Native Cranelift at `none`, `speed`, and `speed_and_size` |
| `rust` | rustc O0, checked against the integer model | rustc O2 and selected daemon or codegen backends |
| `both` | Rust and CLIF references | Rust and CLIF candidates |
| `c` | C at O0, checked against the integer model | The same source at O2 |
| `cpp` | C++20 at O0, checked against the integer model | The same source at O2 |
| `zig` | Zig Debug, checked against the integer model | Zig ReleaseSafe |
| `go` | Go with `-gcflags=all=-N -l` | Default Go compilation |
| `java` | javac bytecode under `java -Xint` | The same bytecode under the default JVM |
| `ocaml` | Native classic rules with disabled inlining | Native `-O3` |
| `haskell` | GHC O0 | GHC O2 |
| `javascript` | Integer model | Node.js BigInt runtime execution |
| `bend` | Model | Generated C at O0 and O2 |
| `rocq` | Model | Extracted OCaml with classic rules and `-O3` |
| `fstar` | Model | Extracted OCaml with classic rules and `-O3` |
| `native` | Rust, C, C++, and Zig baselines | Each language's optimized mode |
| `wasm` | Integer model | Wasmtime Cranelift, Winch, and the spacewasm interpreter |
| `swift` | Swift at `-Onone`, checked against the integer model | The same source at `-O` |
| `kotlin` | Kotlin/JVM with `-Xno-optimize` | Default Kotlin/JVM bytecode optimization |
| `verilog` | Integer model | Icarus Verilog and Verilator |
| `datalog` | Integer model | Souffle |
| `prolog` | Integer model | SWI-Prolog, Scryer Prolog, and Trealla Prolog |
| `chicken` | Integer model | CHICKEN Scheme |
| `lean` | Integer model | Lean kernel, interpreter, and native O0 and O2 |
| `all` | All references | All lanes |
<!-- ste-enable paragraph-length sentence-length -->


The default generation profile is `scalar-v2`.
Generated cases use 128 input pairs.
`--generation scalar` cases use 116 input pairs.
Inputs cover zero, integer limits, shift boundaries, bit patterns, and seeded random values.

Use `--size` to select the generated step count.
Loops execute at most 32 iterations.
Integer arithmetic wraps explicitly, and shifts use masked counts.
A `scalar-v2` result folds the accumulator after every step into a checksum.
The checksum makes early changes harder for later steps to erase.
See the [architecture and semantics](architecture.md#case-language) and [case schema 2](architecture.md#case-schema-2).

The process timeout is separate from the total campaign duration.
Use [campaign options](cli-reference.md#campaign-options) for defaults, accepted ranges, and candidate constraints.
A cold compiler build can need a longer deadline.

The C lane uses `cc` by default.
Select another compiler with `--c-compiler`.
Both C optimization levels use the same source.

The shared C-family source uses unsigned wrapping arithmetic, masked shifts, and explicit rotation, signed-order, and arithmetic-shift helpers.
A missing compiler produces `unavailable`.
Compile and execution failures remain campaign observations.
Before each compiler invocation, the runner invalidates its owned output file.
A zero-exit build without an eligible artifact reports `compiler_failure` at phase `artifact`.
An eligible artifact has the executable bit and a complete ELF or Mach-O header.
A truncated header or an unknown format fails this check, even when the executable bit is set.
The runner does not execute an older output, even for the same optimization mode.

Use `--compiler-matrix` with `c`, `cpp`, `native`, or `all` to add independent C-family driver requests.
C requests add Clang, GCC, TinyCC, and `zig cc`.
C++ requests add Clang++, G++, and `zig c++`.
Each compiler retains separate paths, versions, flags, source hashes, baseline checks, and candidate results.
Driver names can be aliases. Read the captured version before you claim distinct compiler families.

Missing or unsupported drivers remain non-success observations and do not hide other compiler results.
The [C-family contract](architecture.md#c-compiler-assumptions) states the exact integer rules.

Use `--lane bend` for Bend 2.0.39.
[`nix/bend.nix`](../nix/bend.nix) pins its release.
Each model word uses two `U32` limbs.
Carry, borrow, multiplication, shifts, signed comparison, loop counts, and decimal output preserve all 64 bits.

Recursion uses decreasing `Nat` fuel. No generated definition uses `@unsafe`.

```sh
./target/debug/compiler-lab run --lane bend --cases 4 --seed 17 --size 24 \
  --timeout-ms 120000 --out runs/bend-comparison
```

`--bend-compiler` selects the frontend. `--c-compiler` selects the compiler for its generated C.
`--bend-compiler` needs a Bend lane, and any other lane rejects it as an invalid argument.
Reports separate type checking, C extraction, native O0 execution, and native O2 execution.
The backends are `bend-typecheck`, `bend-extract-c`, `bend-native-c-O0`, and `bend-native-c-O2`.
Bundles retain `case.bend` and the current `case.bend.c` when extraction succeeds.

Frontend acceptance does not replace runtime comparison or prove the generated C or native bytes.
Bend's JavaScript target is not selected.
The [pinned Bend guide](https://github.com/bendlang/bend/blob/9e8d7b7958ebb3bb72464dfb6b6b5f06949fbcad/guide/GUIDE.md) defines its source and target interfaces.

Rocq represents each word as an integer modulo $2^{64}$.
Its checked definitions preserve signed comparisons, masked shifts, branches, and bounded loops.
The lane checks `case.v`, extracts `CaseRocq.ml`, and compares native OCaml output with the model.

```sh
./target/debug/compiler-lab run --lane rocq --cases 4 --seed 17 --size 24 \
  --timeout-ms 120000 --out runs/rocq-comparison
```

`--rocq-compiler`, `--ocaml-compiler`, and `--ocamlfind` select the tools.
The supported shell supplies Rocq, Stdlib, OCaml, and Zarith.
Reports separate source checks, extraction, and native execution.
The backends are `rocq-check`, `rocq-extract-ocaml`, `rocq-native-ocaml-classic`, and `rocq-native-ocaml-O3`.
Bundles retain the source, extraction command, generated OCaml, and native driver.
Rocq acceptance does not prove that the extracted or compiled program is correct.

F* uses `FStar.UInt64` with modular arithmetic and checked shift counts.
Each generated step has a total function type. Recursive loop functions have explicit termination measures.
The lane verifies `case.fst`, extracts `Case.ml`, and executes it through the F* OCaml runtime.
The backends are `fstar-check`, `fstar-extract-ocaml`, `fstar-native-ocaml-classic`, and `fstar-native-ocaml-O3`.

```sh
./target/debug/compiler-lab run --lane fstar --cases 4 --seed 17 --size 24 \
  --timeout-ms 120000 --out runs/fstar-comparison
```

`--fstar-compiler`, `--ocaml-compiler`, and `--ocamlfind` select the tools.
The F* environment helper supplies its runtime packages. It does not replace the selected OCaml compiler.
Reports separate verification, extraction, and native execution.
Bundles retain `case.fst`, its checked artifact, extracted OCaml, and the native driver.
F* verification does not replace runtime comparison or prove the native bytes.



The Wasm lane executes the same Core Wasm bytes with Wasmtime Cranelift, Winch, and the independent spacewasm interpreter.
Separate workers enforce the selected process timeout.
Bundles retain the module, engine source identity, execution category, and module hash.

Spacewasm uses revision `778a37dd52c37af1a12179f9f7c4aa296c2e60c6`.
Observations use phase `interpret` and category `interpreter_execution`.
They make no compiler or proof claim.
Only a completed execution with one `i64` result can pass.
Fuel exhaustion, traps, pauses, invalid bytes, and validation errors remain failures.
The worker does not increase fuel or select another engine after failure.

The default Cargo features include spacewasm.
A build with `--no-default-features` reports that strategy as `unavailable`.
The adapter uses the existing Rust allocator and serial access to the interpreter allocator interface.
Compiler benchmarks still select only Cranelift and Winch.

## Lean kernel and compiler comparison

The optional `lean` lane uses Lean 4.33.1 without changes to the statement-audit or repair toolchains.
Select `--lean-compiler`, `--lake`, `--leanc`, and `--c-compiler` for explicit executable paths.
The source uses `UInt64`, masked shifts, explicit signed helpers, and structurally bounded loops.

```sh
./target/debug/compiler-lab run --lane lean \
  --cases 1 --seed 45 --size 3 --timeout-ms 600000 \
  --out runs/lean-comparison
```

The lane separates `lean-kernel`, `lean-interp`, `lean-native-O0`, and `lean-native-O2`.
Without the prepared Lean setup, all four report `unavailable` with a prerequisite note.
Kernel checks use ordinary proof reduction, not `native_decide`.
Official replay and Nanoda must accept the declarations and reject each required invalid control.
The invalid controls include the Arena test and the published bug-hunt proofs for lean4 PR 14576, PR 14613, PR 14616, PR 14806, and PR 14807.
Nanoda accepted the PR 14807 bogus proof on Lean 4.33.0, so a gate of the official kernel plus Nanoda alone cannot accept that proof on that pin.

Each execution compares with both the kernel values and the independent model.
Mismatch evidence names the stage, scalar input index, output word index, and both values.
An output-only buffer error cannot hide behind a correct return word.

Bundles retain Lean source, generated C, executable identities, commands, and independent kernel evidence.
The native C command includes Lean's recorded library prefix.
Concrete kernel agreement does not prove the Lean compiler correct.

Set `COMPILER_LAB_LEAN_LASM` to request the optional Lasm identity check.
A missing executable produces `unavailable`.
The published Lean 4.35/WASI preview1 path remains unsupported by this lane's Wasmtime host.
The report does not claim Wasm execution for that selection.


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

## Other language tools

The pinned shell supplies Zig 0.14, Go, a JDK, OCaml, GHC, and Node.js.
Use the [CLI tool options](cli-reference.md#campaign-options) to select caller-owned installations.
Every compiled baseline must match the integer model before optimized comparison.
Java uses the same javac bytecode under interpreter-only and default JVM execution.
These are runtime modes, not javac optimization levels.
Use the separate [HotSpot method check](validation.md#hotspot-method-compilation) for C2 installation evidence.
JavaScript executes once under Node.js and reports no native O0/O2 claim.

## Verilog differential lane

```sh
./target/debug/compiler-lab run \
  --lane verilog --cases 3 --size 4 --seed 53 \
  --timeout-ms 900000 --out runs/verilog
```

The lane emits one combinational module `generated.v` and one `testbench.v`.
Every constant has an explicit `64'h` size, and every shift count masks to 63.
`$signed` appears only inside a self-contained helper that takes and returns plain 64-bit vectors.
The testbench prints the result and every output word in the format that the shared parser accepts.
The bundle keeps those two names, and the Rocq `case.v` never collides with them.

Three backends run the same source.
`verilog-icarus` elaborates with `iverilog -g2012` and executes `case.vvp` with `vvp`.
`verilog-verilator-O0` and `verilog-verilator-O3` build a native executable with `verilator --binary`, and the model optimization is separate from the C++ build.
The report names Icarus, `vvp`, Verilator, and the C++ compiler, with paths, BLAKE3 values, and versions.
It also keeps each optimization mode's generated C++ in its own directory, `verilator-O0` or `verilator-O3`.
That ownership prevents one mode from executing another mode's executable.
The runtime banner is suppressed with `+verilator+quiet`, so only case words reach the parser.
Use `--iverilog`, `--vvp`, and `--verilator` to select executable paths.
A missing tool reports `unavailable`, and no backend substitutes another simulator.

The [pinned tool file](../nix/verilog.nix) supplies Icarus Verilog 13.0 and Verilator 5.048.
It disables one Verilator lexer rewrite that fails on Darwin 26 hosts.
`cargo test --locked --test source_languages -- --ignored verilog_preserves_integer_branch_and_loop_boundaries` covers every operation, the shift boundaries, the switch shapes, and the buffer cases on all three backends.
`verilog_mixed_signed_ternary_mutation_produces_a_mismatch` shows that an emitter that mixes `>>>` inside an unsigned ternary context produces different words.
Malformed output reports `invalid_output`, an elaborator failure reports `compiler_failure`, a simulation failure reports `execution_failure`, and a deadline reports `timeout`.

## Datalog differential lane

```sh
./target/debug/compiler-lab run \
  --lane datalog --cases 3 --size 4 --seed 54 \
  --timeout-ms 900000 --out runs/datalog
```

The lane writes one stratified program `case.dl`.
Every operation is an unsigned functor expression, so the engine evaluates the same bits as the model.
Signed comparison flips the sign bit, and an arithmetic right shift fills the high bits with two explicit rules.
Each loop becomes a recursive relation over `j`, and each switch becomes one rule per label plus a default rule.
The result relation is an unordered set of tuples, so the lane reads `result.csv` itself.
It needs exactly one tuple for every in-range key and no tuple outside the range.
Duplicate, missing, extra, or malformed tuples report `invalid_output`.

Two modes run the same program.
`datalog-souffle-interpreter` evaluates with `souffle -D`.
`datalog-souffle-compiled` builds a native executable with `souffle -o`, then runs it.
The report keeps the Souffle version and word size, and the C++ compiler that the verbose build shows.
A domain probe writes `18446744073709551615` and reads it back before any case runs.
A 32-bit engine reports `unavailable`, because it cannot hold a model word.
Use `--souffle` to select the engine path.
A missing engine reports `unavailable`, a parse failure reports `execution_failure`, a failed build reports `compiler_failure`, and a deadline reports `timeout`.

The [pinned tool file](../nix/souffle.nix) turns on `SOUFFLE_DOMAIN_64BIT`, and the stock nixpkgs build keeps it off.
`cargo test --locked --test source_languages -- --ignored datalog_preserves_integer_branch_and_loop_boundaries` covers every operation, the shift boundaries, the switch shapes, and the buffer cases in both modes.


## Prolog differential lane

```sh
./target/debug/compiler-lab run \
  --lane prolog --cases 12 --size 6 --seed 55 \
  --timeout-ms 600000 --out runs/prolog
```

The lane writes one program `case.pl`.
Each operation uses an arithmetic functor.
`xor(A, B)` stands in for the operator `xor`, because Scryer and Trealla have no such operator.
Each loop is a tail-recursive predicate, and each switch is one clause of guarded `=:=` arms.
A shift count and its complement stay in named variables.
Head literals are not used as switch keys, because Scryer does not match a large head integer.
A store list keeps one `Index-Word` pair per write, and a reader keeps the last write for each output index.
The final word and every stored word print one per line.

Four engine modes run the same program.
`prolog-swi` runs `swipl -q`.
`prolog-swi-O` adds the `-O` optimisation.
`prolog-scryer` runs `scryer-prolog -f`.
`prolog-trealla` runs `tpl -q`.
The report keeps the version of every engine.
Scryer prints a singleton warning on standard output, so the reader drops comment lines that start with `%`.
A missing engine reports `unavailable`, a failing goal or exception reports `execution_failure`, bad text reports `invalid_output`, and a deadline reports `timeout`.
Use `--swipl`, `--scryer-prolog` and `--tpl` to select the engine paths.

The [pinned tool set](../nix/prolog.nix) adds all three engines.
`cargo test --locked --test source_languages -- --ignored prolog_preserves_integer_branch_and_loop_boundaries` covers every operation, the shift boundaries, the switch shapes, and the buffer cases on all four modes.

All four differential lanes run from pinned tools with `nix/rerun-lanes.sh`.
See [pin the lane tools](development.md#pin-the-lane-tools) for the manifest.

## CHICKEN differential lane

```sh
./target/debug/compiler-lab run \
  --lane chicken --cases 12 --size 6 --seed 56 \
  --timeout-ms 900000 --out runs/chicken
```

The lane writes one program `case.scm`.
Every result passes through `bitwise-and` with a 64-bit mask, and every shift count passes through `bitwise-and` with 63.
A 64-bit constant comes from four 16-bit limbs, so no literal leaves the fixnum range.
An arithmetic right shift converts the value to signed and then divides with floor rounding.
CHICKEN masks a negative shift count, so the emitter divides instead of shifting right.
Each loop is a named `let`, and each switch is a `cond` with `=` arms.
`Load` and `Store` use a vector that each call clears.

Three paths run the same program.
`chicken-csi` runs `csi -s case.scm` and needs no C stage.
`chicken-O0` and `chicken-O3` run `csc` at that optimisation level and keep the generated C source with `-k`.
The report keeps the CHICKEN version, the C compiler command that `csc -dry-run` shows, and the hash of each artifact.
A missing tool reports `unavailable`, a failed translate reports `compiler_failure`, a failed run reports `execution_failure`, bad text reports `invalid_output`, and a deadline reports `timeout`.
Use `--csc` and `--csi` to select the tools.

`--chicken-inject-fixnum-arithmetic` adds a fourth backend `chicken-O3-fixnum` with `-fixnum-arithmetic`.
That flag assumes small-integer arguments, so this backend must disagree with the model.
Its words print as signed decimals, so the lane reads them as signed 64-bit words.
The other three backends keep the oracle comparison.

The [pinned tool file](../nix/chicken.nix) adds CHICKEN to the dev shell.
`cargo test --locked --test source_languages -- --ignored chicken_preserves_integer_branch_and_loop_boundaries` covers every operation, the shift boundaries, the switch shapes, and the buffer cases on all three paths.

The source-language boundary suite covers every operation, all masked shift counts, branch signedness, zero loops, maximum loops, and seeded compositions.
Run it with `cargo test --locked --test source_languages -- --ignored` in the pinned shell.


## Check scalar domain contracts

The [determinism extension](../extensions/determinism/consume.py) compiles explicit domain sources outside the generic case model.
It compares Rust, C, and Go with an independent arbitrary-precision Python reference.
The `signed-scale` contract defines signed scale adjustment with modulo-64 shift counts.
The `mix64` contract defines salted integer key mixing with unsigned wrap arithmetic.
The manifest and ordered corpus bind widths, signedness, overflow, shifts, inputs, source identities, and expected results.

```sh
python3 extensions/determinism/consume.py run --out runs/domain-contracts
python3 extensions/determinism/consume.py inspect runs/domain-contracts
```

Use `--rustc`, `--cc`, and `--go` to select compiler paths.
The supported targets are Linux and macOS on x86-64 and ARM64.
The consumer checks compiler target identities before execution.
Rust and Go define the signed conversions and arithmetic shifts.
C needs eight-bit bytes and exact `uint64_t`. Its unsigned helper supplies sign bits without implementation-defined signed shifts.

The shift fault and its isolated repetition return exit code `1`.
The report identifies each differing contract, input index, argument pair, expected value, and observed value.
Each difference keeps `contract`, `index`, `input`, `expected`, and `actual`.

```sh
python3 extensions/determinism/consume.py run \
  --fault-shift --out runs/domain-shift-fault
python3 runs/domain-shift-fault/consume.py repeat \
  runs/domain-shift-fault --out runs/domain-shift-repeat
```

Retain the complete output directory. It includes source snapshots, inputs, tool identities, commands, process output, artifacts, and exact integer results.
Repetition checks content identities and uses fresh compilation directories.
It does not restore compiler installations.
Reference failures, missing tools, malformed output, partial execution, and resource stops cannot establish agreement.

The optional `generated --lab <executable>` command consumes a separate CLIF campaign through the supported external evidence reader.
Its result does not contribute to domain agreement.
The standard `run` command does not accept imported domain source.
Selected-input agreement is not a proof. The deliberate fault is not an upstream compiler reproduction.

Run only trusted domain sources.
The extension limits processes and storage, but does not provide a security sandbox.

## Select optional Rust backends

Optional candidates need `--lane rust`, `both`, `native`, or `all`.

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
`replay` needs a case bundle, not a campaign directory.
The error names an absent `case.json` or `config.json` at the selected path.
`replay` executes the saved configuration and records current compiler identities in a separate `tools.json`.
It leaves the original bundle unchanged.
Failure bundles retain the lane, toolchain, compiler paths, Rust candidates, GCC paths, and timeout.

See [replay bundle contents](results.md#replay-bundles) for the saved files and configuration.
Read [results and evidence](results.md) for report fields, outcomes, exit codes, and failure diagnosis.
Preserve the complete campaign output when reproduction needs workspace snapshots or compiler command archives.

## Vary the operation set

`generate`, `run`, and `guided` accept one frozen operation subset.
Use `--operations` for an explicit list.
Use `--mask-seed` and `--mask-count` for one draw from the version 1 catalogue.
The mask needs the `scalar-v2` generation profile.

```sh
mkdir -p runs
MASK_DIR="$(mktemp -d "$PWD/runs/mask.XXXXXX")"
./target/debug/compiler-lab generate \
  --seed 42 --size 24 --operations add,xor --out "$MASK_DIR/original"
./target/debug/compiler-lab replay \
  "$MASK_DIR/original" --out "$MASK_DIR/replay"
```

The generator and the guided mutator use only admitted operations.
The runner validates every case before it evaluates the case.
A masked campaign writes `operation-mask.json` in each retained bundle.
The binding joins the policy version, the mask digest, and the case bytes.
Two masks can produce identical bytes, and the binding still separates the trials.
`replay` and `reduce` refuse a changed mask, changed case bytes, or a binding from another mask.
A reduced case keeps the original mask even when it uses fewer operations.
Reports record the mask and the trial identity.
Guided decisions record the mask digest and the trial digest.

## Reduce a failed case

Select an actual bundle from your campaign's `failures/` directory.
The reduction bundle needs `case.json`, `config.json`, and `report.json`. The error names an absent file.
For a failure at case zero with seed one:

```sh
./target/debug/compiler-lab reduce \
  runs/comparison/failures/case-000000-seed-1 \
  --max-evaluations 128 --out runs/reduced-case
```

A successful campaign does not contain this example failure bundle.
Do not create an artificial failure directory.

`--max-evaluations` defaults to `128` and accepts `1` through `10000`.
The reducer first reproduces the selected failure.
An unsupported failure prints `The original report has no supported compiler defect.` and exits `1`.
For a generated case, it removes input rows and step chunks, then simplifies constants, branches, and loops.
Each accepted change must preserve the backend, phase, failure type, and valid reference results.

The output retains `original/`, a replay bundle, `reduction.json`, and `work/` scratch directories.
The report records `evaluations`, `accepted_reductions`, `attempts`, and `final_evaluation`.
The evaluation limit defaults to `128` and accepts `1` through `10000`.
A limit of one only rechecks the original case.
A complete search establishes a local minimum for the listed transformations, not a global minimum.

Supported targets include verified mismatches and numeric exit failures.
Compiler failures need a verified panic diagnostic.
The reducer rejects reference defects, environment failures, unavailable tools, unverified compilers, timeouts, invalid output, and signal exits.

The Verilog lane is a reduction target for witnessed simulator relations.
The predicate needs all three simulator backends after successful builds.
One divergent backend needs the other two to agree with the integer model.
That case names the backend and its agreeing references.
When all three simulators agree with each other and differ from the model, the target names `verilog-simulators` and `integer-model`.
A family disagreement is never attributed to one simulator.

A saved `generated.v` selects retained mode. Without that file or a reduction report, a saved `candidate.v` also selects retained mode.
The search can remove input rows or reduce either word in a row. It keeps the original schema, seed, instructions, buffers, contract, and module bytes.
Each input set gets a fresh testbench. A local minimum applies only to these input changes.

`original/` keeps the retained module and original case. `candidate.v` holds the exact module for the final witness.
`reduction.json` records `rtl.witness_mode`, `rtl.candidate_blake3`, `rtl.candidate_retained`, and the simulator programs.
For a retained reduction, `replay` checks the reference program against `original/case.json` and the module against the recorded digest.
It refuses a changed program or module instead of testing a different pair.

Malformed or X-valued output, timeouts, elaboration failures, absent tools, and a repaired candidate are not targets.
A proof-only refutation and a sequential trace stay unsupported.

The C and C++ lanes are reduction targets.
Each optimized wrong result needs one agreeing non-optimized reference from the same driver.
The C driver matrix adds `clang`, `gcc`, `tcc`, and `zig-cc` references.
The C++ driver matrix adds `clang++`, `g++`, and `zig-cpp` references.
A candidate mismatch must keep every output word, exit successfully, and agree with its reference.
A failed or mismatching reference, an oracle disagreement, a stale executable, an absent tool, malformed output, a timeout, or an unrelated failure stays an investigation.

A supported C-family reduction writes `export/` beside the minimized bundle.
`export/case.cpp` or `export/case.c` holds the minimized source.
`export/reproduce.sh` holds the exact compile command and the run command.
The script needs no compiler-lab internals.
The reducer rebuilds and runs the exported program before it finishes.
`export/reproduction.json` records the backend, phase, outcome, program, arguments, expected values, and observed values.
Its `status` is `verified` only when the fresh run matches the retained wrong result.
An `unverified` export keeps the original evidence.
`reduction.json` records the same reproduction summary.

External language observations lack the compiler-verification record that the reducer needs.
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
The command preserves manifests, the lockfile, the toolchain file, `src/`, `tests/`, and three `nix/` assets under `source/`.
The probe compiles without debug info, so the storage limit admits the crate.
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
An absent Rust toolchain reports each request `unavailable` and fails the self-test with exit `1`.

## Control run storage

`guided`, `coverage`, `self-test`, `benchmark`, `dataset`, `native-candidate`, and validation commands accept storage limits.
Ordinary `run`, `generate`, `replay`, and `reduce` commands do not expose these options.

| Option | Default | Boundary |
| --- | --- | --- |
| `--max-storage-mib` | 2048 MiB | Logical regular-file bytes inside the run directory |
| `--min-free-mib` | 1024 MiB | Available space on the run filesystem |

`--max-storage-mib` accepts `1` or more.
`--min-free-mib` accepts `0` or more.

Example bounded campaign:

```sh
./target/debug/compiler-lab guided \
  --cases 128 --seed 1 --size 24 \
  --max-storage-mib 2048 --min-free-mib 1024 \
  --out runs/bounded-guided
```

A storage stop reports the used bytes, the maximum, and the free space.
`benchmark` checks storage before its git probes, so a stop keeps the counts.
On `self-test`, each stopped result keeps those counts in its `note`.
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

`guided.json` records limits, usage, `storage_limited`, and `stop_reason`.
A complete pass records `detail` with its guided-case count and retained corpus counts.
Its results record trial removal state.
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

## Dataset export and native candidates

An absent `native-candidate` input is an invalid argument that names its path.
`dataset` writes `report.json` with kind `teacher_corpus` and schema 1.
That report holds `groups`, `records`, `held_out_operation_combinations`, and `split_rule`.
`--optimization` accepts `none`, `speed`, or `speed_and_size`. The default is `speed`.
`--mnemonic-target` adds an experimental instruction and label view beside the exact byte directives.
`--assembler` defaults to `clang`, and `--disassembler` defaults to `llvm-objdump`.
The initial fragment accepts only an `aarch64-apple-darwin` target.
The exporter reassembles that view and requires the exact finalized bytes.
A changed byte, unsupported target, or absent tool reports `unavailable` or `non-round-tripping`.
The byte-directive `teacher.s` and `final.bin` remain authoritative.
`dataset` writes canonical programs, teacher artifacts, public feedback inputs, private scored inputs, and deterministic structural splits.
Semantic identities include the ordered operations and exact constants.
Cases with the same structure stay in one split.
Compilation prompts exclude seeds, sample vectors, and teacher assembly.
The feedback set retains all original boundary pairs and switch-label inputs.
Agreement on these public inputs never counts as held-out agreement.

Use `byte_overlap` in `report.json` to check whether a held-out operation group produced bytes that also occur in training.
The comparison needs the same compiler, lab executable digest, target, calling convention, optimization level, flags, and target features.
It verifies each retained `final.bin` against its recorded SHA-256 digest and compares the bytes before it reports a match.

| Evaluation status | Meaning |
| --- | --- |
| `seen` | At least one training record matches. `matching_training_records` lists the verified matches by semantic identity. |
| `unseen` | The evaluation bytes are valid. The comparable training group is complete, has at least one record, and contains no match. |
| `unknown` | Evidence is missing, invalid, or not comparable. It cannot establish a match or exclude one. |

`byte_overlap.counts` gives the number of evaluation records with each status.
The diagnostic does not change the split or read private scoring inputs.
In the [arm64 control](../validation/dataset_byte_overlap/receipt.json), `rotate_left(x, 0)` matched nine training records, including `add(x, 0)`.
The match establishes byte equality for that configuration, not source equivalence.

The shared case reader checks type and size on the opened file.
Each read stops at one MiB plus one byte, then refuses excess input.
Unix opens use nonblocking mode, so FIFOs need no writer for refusal.
Regular-file symbolic links and complete exact-limit input remain supported.

```sh
./target/debug/compiler-lab dataset \
  --case src/validation/assembly_proof/scalar.json \
  --case src/validation/assembly_proof/branch.json \
  --out runs/compiler-dataset
./target/debug/compiler-lab native-candidate \
  --case src/native_candidate/fixtures/scalar.json \
  --assembly src/native_candidate/fixtures/scalar.s \
  --isolation darwin --out runs/native-scalar
```

`--benchmark-samples` adds a separately named kernel-batch measurement. The default zero disables it.
`--benchmark-warmups` selects untimed batches before those samples.
`execution_cost` retains the owned process wall time with launch, mapping, and output.
`kernel_batch_cost` retains one duration per batch of all declared inputs.
The clock pair surrounds the ABI-preserving wrapper and the artifact call that it makes.
The wrapper saves and restores registers and compares the ABI result.
Buffer reset and output inspection occur outside that pair.
Each sample names its overhead: two clock reads, the wrapper register save and restore, and the wrapper ABI comparison.
Warmups, sample count, batch size, artifact digest, case digest, host, and clock source stay inspectable.
The loop and clock reads share the runner process with untrusted candidate code.
A timing value supplied by a candidate is not authoritative.
Missing, forged, or inconsistent telemetry reports `invalid_telemetry`.
A wrong result, crash, timeout, ABI change, or incomplete sample receives no successful performance result.

The model supplies the complete assembly function.
The assembler encodes it without a compiler repair step.
Admission checks symbol bounds, relocations, exact code placement, native results, and ABI preservation.

Darwin uses the retained sandbox policy.
`--isolation` accepts `darwin`, `apple-container`, or `unavailable`.
`--max-steps` accepts `1` through `1000000`.
The Apple-container adapter uses its declared image and an isolated work directory.
Unavailable isolation prevents execution.
Ordinary process and storage limits alone do not authorize candidate execution.

```sh
./target/debug/compiler-lab native-candidate \
  --replay runs/native-scalar --out runs/native-scalar-replay
```

Replay checks retained source and artifact identities without another model call.
Add `--proofs-root` for fresh exact-artifact admission. An absent proof closure reports `unavailable`.
An absent case or assembly file is an invalid argument, and the command reports exit `2`.
`--supplement` needs `--proofs-root` and an existing file.
A proof-enabled result needs two fresh kernels and every rejection control.
Unsupported instructions and incomplete proofs remain non-proof outcomes.

The bounded input reader checks regular-file type on the opened handle.
Unix opens use nonblocking mode, so FIFO metadata needs no writer for refusal.
Regular-file symbolic-link aliases and complete input at the byte limit remain eligible.
These checks do not establish an atomic snapshot or an operating-system security boundary.

Native candidate validation decodes the same captured bytes that `case-original.json` retains.
It does not reopen the source case path after capture.
The canonical case, checker inputs, and semantic identity use that one captured case.
Malformed JSON and invalid case schemas still report `reference_failure`.

Reports retain `attempt`, `generation_metadata_trusted`, `timings_ms`, `assembly_sha256`, and `native_checks`.
Buffered prompts state lengths and pointer roles, not checker-only buffer values.
A stopped candidate and a replay refusal end their detail with one full stop.
An unproved placeholder detail ends with one full stop.
Observe the return word and all output words after every call.


### Compare feedback with a first attempt

Declare the attempt budget and feedback-call budget at export.
The export gets 128 private pairs per case variant from operating-system entropy.
The prompt, case seed, and feedback inputs cannot determine this stream.
`comparison.json` freezes the policy and both input identities.
`feedback.json` contains public cases. `evaluator/scored.json` contains private cases.

Give the external generator only the compilation prompt and `feedback.json`.
Do not give it the export directory, `checker.json`, evaluator files, final reports, or final replay bundles.
The evaluator directory and `scored.json` use owner-only permissions. This does not isolate two processes with the same account.
Use a separate account or filesystem boundary for an untrusted generator.

This example uses retained assembly fixtures instead of a model:

```sh
./target/debug/compiler-lab dataset \
  --case src/native_candidate/fixtures/scalar.json \
  --attempt-budget 2 --feedback-budget 2 --out runs/feedback-export
COMPARISON=$(python3 - <<'PY'
import json
from pathlib import Path
root = Path("runs/feedback-export")
entry = json.loads((root / "report.json").read_text())["records"][0]
print((root / entry["record"]).parent)
PY
)
./target/debug/compiler-lab native-candidate \
  --comparison "$COMPARISON" --feedback \
  --assembly src/native_candidate/fixtures/wrong-result.s \
  --out runs/feedback-first
```

The first command succeeds. The feedback control exits with status 1.
Its report contains evaluator counterexamples from feedback inputs only.
It neither reads the scored input record nor requests proof admission.
A generator-supplied expected result never supplies evidence.

Submit the correct fixture, then freeze it as the final candidate:

```sh
./target/debug/compiler-lab native-candidate \
  --comparison "$COMPARISON" --feedback \
  --assembly src/native_candidate/fixtures/scalar.s \
  --out runs/feedback-second
./target/debug/compiler-lab native-candidate \
  --comparison "$COMPARISON" \
  --assembly src/native_candidate/fixtures/scalar.s \
  --out runs/feedback-final
./target/debug/compiler-lab native-candidate \
  --replay runs/feedback-first --out runs/feedback-first-replay
./target/debug/compiler-lab native-candidate \
  --replay runs/feedback-final --out runs/feedback-final-replay
```

The first replay retains the expected failure.
The final report scores the first and final candidates separately, after the final selection.
It retains both sources and records two actual feedback calls.
Each feedback submission consumes one attempt, even if its source repeats.
Final submission can reuse only the last source without another attempt.

Another final check against this comparison rejects. Replay remains available without a model call.
Add `--proofs-root` to final scoring and final replay for fresh proof admission on the final candidate.
First-attempt scores and feedback checks do not request proofs.
Final selected-input agreement does not establish universal correctness.

Use a separate export for the overfit control:

```sh
./target/debug/compiler-lab dataset \
  --case src/native_candidate/fixtures/scalar.json \
  --attempt-budget 1 --feedback-budget 1 --out runs/overfit-export
OVERFIT=$(python3 - <<'PY'
import json
from pathlib import Path
root = Path("runs/overfit-export")
entry = json.loads((root / "report.json").read_text())["records"][0]
print((root / entry["record"]).parent)
PY
)
./target/debug/compiler-lab native-candidate \
  --comparison "$OVERFIT" --feedback \
  --assembly src/native_candidate/fixtures/feedback-only.s \
  --out runs/overfit-feedback
./target/debug/compiler-lab native-candidate \
  --comparison "$OVERFIT" \
  --assembly src/native_candidate/fixtures/feedback-only.s \
  --out runs/overfit-final
./target/debug/compiler-lab native-candidate \
  --replay runs/overfit-feedback --out runs/overfit-feedback-replay
./target/debug/compiler-lab native-candidate \
  --replay runs/overfit-final --out runs/overfit-final-replay
```

The feedback check and intermediate replay pass.
The final scored-set check and final replay exit with status 1.
The [native smoke driver](../nix/native-candidate-smoke.py) executes both comparisons, disclosure checks, controls, and intermediate and final replay.

### Hand off one public reply

`native-candidate --feedback` writes `public-handoff/reply.json` with schema 1.
The reply names the public prompt, the attempt, the candidate digest, the outcome, and at most one witness.
A witness lists the public invocation indices, the exact inputs, any buffer setup, the output index, and the expected and actual words.
The policy allows 16 trials, 120 seconds, and 4096 reply bytes.
Only this reply file is for local handoff.
Keep the comparison ledger, `evaluator/scored.json`, the audit, and every other evidence file private.
Replay checks `public-witness-audit.json` and does not create a new reply.
No command sends the reply or opens a network connection.

The separate learned-model consumer keeps weights, trainers, sampler policy, and experiment results outside this repository.
An inference result does not establish trainer support.
Released, adapted, reasoning-mode, and diffusion-canvas conditions need separate evidence.

## Serve local research requests

Start the Unix socket server from the repository root. Use a private directory and a short socket path.

```sh
RPC_ROOT=$(mktemp -d /tmp/clab-rpc.XXXXXXXX)
printf '%s\n' "$RPC_ROOT/research.sock"
./target/debug/compiler-lab serve-local-research \
  --socket "$RPC_ROOT/research.sock" --session-root "$RPC_ROOT/sessions"
```

In a second terminal, set `RPC_SOCKET` to the printed path. Use the [Python client](../examples/research_rpc.py) in the same repository.

```sh
PYTHONPATH=examples python3 - "$RPC_SOCKET" <<'PY'
import sys
from research_rpc import ResearchClient, decode_case

with ResearchClient(sys.argv[1]) as client:
    generated = client.generate(seed=2**64 - 1, size=8)
    result = client.compare(decode_case(generated["case"]))
    print(result["outcome"])
    print(client.replay(result["evidence_handle"])["outcome"])
PY
```

The wire format uses decimal strings for unsigned 64-bit words. `hello` lists the accepted targets and limits.
The server accepts one active operation per connection. Only that connection can cancel it or use its evidence handles.
Disconnect closes the session and removes its evidence. The server uses the operator's trusted tools and does not accept executable paths from clients.

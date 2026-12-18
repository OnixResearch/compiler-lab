# Architecture and trust boundaries

[Documentation index](index.md) · [Comparison workflows](workflows.md)

Compiler-lab combines a deterministic case model, compiler adapters, bounded child processes, and retained execution evidence.
Optional validation lanes add separate models and proof checkers.
They do not convert concrete compiler comparisons into universal correctness proofs.

## Contents

- [Comparison flow](#comparison-flow).
- [Case language](#case-language).
  - [Case schema 2](#case-schema-2).
  - [C compiler assumptions](#c-compiler-assumptions).
- [Source map](#source-map).
- [Execution boundaries](#execution-boundaries).
- [Evidence and identity](#evidence-and-identity).
- [Claims and limits](#claims-and-limits).
- [Technical sources](#technical-sources).

## Comparison flow

```mermaid
flowchart TD
    Seed[Seed and size] --> Case[Validated case and input pairs]
    Case --> Model[Shared integer evaluator]
    Case --> Emit[Independent language and Core Wasm emission]
    Emit --> Workers[Compiler and execution workers]
    Model --> Compare[Reference and candidate comparison]
    Workers --> Compare
    Compare --> Reports[Reports and replay bundles]
    Compare --> Feedback[Compiler coverage feedback]
    Feedback --> Corpus[Retained successful cases]
    Corpus --> Case
    Reports --> Reduce[Failure-preserving reduction]
```

## Case language

A case contains a schema version, seed, input pairs, and ordered instructions.
Instructions update an accumulator or an optional fixed-length buffer.
The final result also consumes the second input through rotation and XOR.

| Element | Semantics or boundary |
| --- | --- |
| Values | 64-bit integer words |
| Arithmetic | Explicit wrapping addition, subtraction, and multiplication |
| Bit operations | XOR, AND, OR, masked shifts, arithmetic right shift, and rotation |
| Branches | Equality, unsigned comparison, or signed comparison |
| Switches | Exact accumulator match, at most 32 distinct labels, and one default action. |
| Loops | Input-dependent iteration count, with a limit no greater than 32 |
| Generator size | 3 through 256 instructions |
| Generated inputs | `scalar-v1`: 116 scalar pairs. `scalar-v2`: 128 pairs. A switch case holds at most 128 pairs with label boundaries. |
| Saved case schema | Schema 1 or 2, zero through 256 instructions, and 1 through 128 input pairs |

The generator bounds differ from saved-case bounds because reduction can remove instructions and inputs.
[`Case::validate`](../src/case.rs) checks saved-case limits before execution or emission.
[`evaluator.rs`](../src/evaluator.rs) defines pure instruction execution.
[`integer.rs`](../src/integer.rs) defines shared integer operations.
Kani uses these pure functions under its own [proof bounds](formal-verification.md#kani).

`Step::Switch` stores `(label, operation, immediate)` arms and one `(operation, immediate)` default.
The selected action computes `operation(x, y XOR immediate)`.
The selector is the complete accumulator word, without an added mask or offset.
Duplicate labels receive rejection. An empty arm list selects the default.

The fixed [shape corpus](../src/switch.rs) follows Xoranth's [Switch lowering in GCC](https://xoranth.net/gcc-switch/) examples.
It includes dense runs, offset runs, strides, outliers, contiguous blocks, repeated targets, and 64-bit label boundaries.
Generated switch cases place label and adjacent-value inputs before normal scalar inputs.
Every fourth seed selects a switch as its first instruction. Seed 48 selects the compact shape.

CLIF uses `cranelift_frontend::Switch`. Rust and C use native match and switch constructs.
Swift and Kotlin emit their own `switch` and `when` constructs.
Both `generated` and `mutated` cases use these switch shapes.
Wasm uses `br_table` for spans of at most 256 values, with an unsigned 64-bit range check before index conversion.
Wider spans use exact 64-bit comparisons. This prevents truncated indices from selecting a wrong arm.

Saved cases can include `buffers.input` and `buffers.output_len`.
Each buffer contains at most sixteen words.
A `Load` step assigns an indexed input word to the accumulator.
A `Store` step copies the accumulator to an indexed output word.
Each call clears all output words before execution.

The expected vector contains the return word, then every output word, for each scalar input pair.
`Case::output_stride` identifies the words for one call.
Comparisons report both the scalar input index and the output word index.

Buffer indices must lie within their declared regions.
Input memory stays read-only, and output memory remains separate.
Calls, heap allocation, and aliasing buffers remain outside the case language.
Scalar generation retains its existing instruction and input bounds.
The bounded-buffer profile adds valid load and store steps with zero through sixteen input and output words.
Both profiles stay deterministic for a seed and size.

### Case schema 2

Case schema 2 adds observation, operand variety, and more operations to the same instruction set.
The `scalar-v2` generation profile emits it.
Saved schema 1 cases keep their meaning, and they replay without change.
Schema 1 rejects each schema 2 element.

The schema 2 result folds the accumulator into a checksum after each instruction.
The fold is `h = rotl(h, 7) XOR x`, and h starts at zero.
The result is `h XOR rotl(y, 17)`.
Thus a wrong value in an early instruction changes the result, even when a later instruction discards the accumulator.

<!-- ste-disable paragraph-length sentence-length -->
| Element | Semantics |
| --- | --- |
| Operand | `mixed` is `y XOR immediate`. `constant` is the immediate. `input` is y. `first` is the first argument. `saved` reads one of four slots |
| Save | Copies the accumulator into one slot. A slot without a save holds zero |
| Narrow | Applies one operation at 8, 16, or 32 bits, then sign-extends or zero-extends the result. Shift counts use the width minus one as a mask |
| Masked equality | An Equal branch can compare only the bits in a mask |
| Select hint | A branch can request a branchless form. The result does not change |
| Wide hint | A scalar instruction can request 128-bit arithmetic in the CLIF and Rust lanes. The result does not change |
| Division | Unsigned and signed division and remainder. A zero divisor keeps x. Signed division of the minimum by -1 keeps x |
| Minimum and maximum | Unsigned and signed forms |
| Bit counts | Leading zeros, trailing zeros, population count, and byte swap of x. These operations ignore the right operand |
<!-- ste-enable paragraph-length sentence-length -->

The `scalar-v2` generator also changes how it selects instructions:

- About half of the operation weight goes to updates that keep x recoverable: addition, subtraction, XOR, rotation, multiplication, and byte swap.
- Loop bodies use operations without a fixed point, so a wrong iteration count changes the result.
- Half of the constants come from a boundary set.
  The set holds 0, 1, -1, the sign words, 2^k, 2^k - 1, 2^k + 1, high masks, and bit patterns.
- Shift and rotation constants favor counts from 0 through 66.
- A constant never makes its operation an identity, such as `x + 0` or a shift by 64.
- The generator executes each new instruction on every input. A branch pivot comes from an accumulator that one input reaches.
- The pivot search keeps the pivot that splits the inputs best. Branch arms always differ.
- A case holds 128 input pairs: the 100 boundary pairs and 28 seeded random pairs.

The [detection metrics](development.md#measure-generator-detection) measure the effect of each change.

The CLIF builder uses block parameters at branch merges and loop boundaries.
It verifies generated IR before compilation or interpretation.
The Rust emitter uses explicit wrapping arithmetic and masked shifts.
The Wasm emitter creates Core Wasm modules from the same case.
The Wasm lane also executes those bytes with the independent spacewasm decoder, validator, and interpreter.
Its bounded interpreter result remains separate from compiler and proof evidence.

The Swift emitter uses `UInt64`, explicit wrap arithmetic, and bit-preserving signed conversions.
The Kotlin emitter uses primitive `Long` bit patterns and explicit JDK unsigned operations.
Kotlin comparisons use interpreter-only JVM execution in both compiler modes.

Bend words use two `U32` limbs, including the decimal output path.
Its source checks and generated C remain separate from native output comparisons.
The C compiler is part of Bend's native execution path, not an independent Bend backend.

Rocq uses explicit integer normalization modulo $2^{64}$.
It extracts checked definitions to OCaml and compares native results with the shared evaluator.
The proof checker, extraction command, native compiler, and execution retain separate evidence.

F* uses fixed-width word operations with explicit modular arithmetic and checked shift bounds.
Its total step functions and recursive loop measures pass the selected F* checker.
Native comparisons execute the extracted OCaml through the F* runtime library.

Lean uses `UInt64`, explicit signed helpers, masked shifts, and structurally bounded loops.
Its lane separates ordinary kernel reduction, interpreter execution, and native O0/O2 compilation.
Official replay and Nanoda must both accept the kernel declarations and reject the invalid control.
Concrete kernel agreement does not verify the Lean compiler.

Agreement across these paths supplies evidence for the selected inputs, not every possible program.

### C compiler assumptions

The C and C++ lanes compile the same emitter through C11 and C++20 drivers.
The source needs exact-width `uint64_t` support.
Arithmetic uses unsigned wrapping operations and `UINT64_C` constants.
Every variable shift count lies between zero and 63.

Signed comparison flips each sign bit before unsigned comparison.
Arithmetic right shift uses a logical shift and explicit unsigned sign fill.
Zero shifts return the original word before any width-sized expression.
The source uses no negative signed shift or out-of-range unsigned-to-signed conversion.

Zig, Go, Java, OCaml, Haskell, Swift, Kotlin, and JavaScript each retain their own explicit 64-bit emission rules.
JavaScript uses BigInt normalization after every unsigned operation.
Java compares interpreter-only and default JVM execution of identical javac bytecode.
It does not claim a javac O0/O2 optimization comparison.


## Source map

| Location | Responsibility |
| --- | --- |
| [`src/main.rs`](../src/main.rs) | CLI arguments, command dispatch, and exit status |
| [`src/case.rs`](../src/case.rs) | Case data, generation, validation, and text emission |
| [`src/evaluator.rs`](../src/evaluator.rs), [`src/integer.rs`](../src/integer.rs) | Shared reference semantics |
| [`src/engine.rs`](../src/engine.rs), [`src/wasm.rs`](../src/wasm.rs) | CLIF interpretation, native compilation, and Wasm execution |
| [`src/engine/`](../src/engine/) | Compilation receipts, bounded register pressure, and damaged-allocation controls. |
| [`src/wasm/spacewasm.rs`](../src/wasm/spacewasm.rs) | The pinned spacewasm interpreter path for standalone Wasm |
| [`src/lab.rs`](../src/lab.rs) | Campaigns, observations, bundles, and replay |
| [`src/rust_backend.rs`](../src/rust_backend.rs), [`src/codegen.rs`](../src/codegen.rs) | Rust compiler, daemon, and codegen integration |
| [`src/source_backend.rs`](../src/source_backend.rs) | Shared external commands, strict output parsing, and C-family compiler selections. |
| [`src/bend.rs`](../src/bend.rs), [`src/rocq.rs`](../src/rocq.rs), [`src/fstar.rs`](../src/fstar.rs), [`src/zig.rs`](../src/zig.rs), [`src/go.rs`](../src/go.rs), [`src/java.rs`](../src/java.rs), [`src/ocaml.rs`](../src/ocaml.rs), [`src/haskell.rs`](../src/haskell.rs), [`src/javascript.rs`](../src/javascript.rs), [`src/swift.rs`](../src/swift.rs), [`src/kotlin.rs`](../src/kotlin.rs), [`src/verilog.rs`](../src/verilog.rs), [`src/datalog.rs`](../src/datalog.rs), [`src/prolog.rs`](../src/prolog.rs), [`src/chicken.rs`](../src/chicken.rs), [`src/lean.rs`](../src/lean.rs) | Language emitter source. |
| [`src/lib.rs`](../src/lib.rs) | Shared library root. |
| [`src/native_candidate.rs`](../src/native_candidate.rs) | External assembly evaluation and inspection modules. |
| [`src/lab/extraction.rs`](../src/lab/extraction.rs) | Frontend checks, extraction artifacts, and native comparisons. |
| [`src/process.rs`](../src/process.rs), [`src/storage.rs`](../src/storage.rs) | Process deadlines, output capture, and storage guards |
| [`src/coverage.rs`](../src/coverage.rs), [`src/guided.rs`](../src/guided.rs) | Fixed coverage and guided selection |
| [`src/coverage_cache.rs`](../src/coverage_cache.rs), [`src/coverage_map.rs`](../src/coverage_map.rs), [`src/coverage_runtime.rs`](../src/coverage_runtime.rs) | Instrumented build reuse, mappings, and live counters |
| [`src/reduce.rs`](../src/reduce.rs), [`src/self_test.rs`](../src/self_test.rs) | Failure reduction and compiler-lab self-comparison |
| [`src/output.rs`](../src/output.rs) | One quiet writer for the verdict lines |
| [`src/benchmark.rs`](../src/benchmark.rs) | Repeatable component and compiler measurements |
| [`src/capability.rs`](../src/capability.rs) | Versioned capability discovery for execution, reduction, benchmarks, and validation profiles |
| [`src/validation/`](../src/validation/) | Compiler checks, protocol models, and external proof adapters |
| [`src/validation/elf_facts.rs`](../src/validation/elf_facts.rs), [`src/validation/elf_facts/`](../src/validation/elf_facts/), [`extensions/elf_facts/`](../extensions/elf_facts/) | Bounded ELF facts, independent parsing, fixed diagnostic queries, and exact-input replay. |
| [`src/validation/relibc.rs`](../src/validation/relibc.rs), [`nix/relibc.nix`](../nix/relibc.nix) | Pinned Linux sysroot and concrete C-library checks. |
| [`src/validation/relax.rs`](../src/validation/relax.rs), [`src/validation/relax_live.rs`](../src/validation/relax_live.rs), [`nix/relax.nix`](../nix/relax.nix) | Pinned Relax host, scalar comparisons, and live-update scenarios. |
| [`src/validation/hardware.rs`](../src/validation/hardware.rs), [`src/validation/hardware/`](../src/validation/hardware/) | Versioned hardware contracts, frozen manifest bindings, and supplied evidence admission. |
| [`src/validation/rtl_equivalence.rs`](../src/validation/rtl_equivalence.rs), [`src/validation/rtl_equivalence/fixtures/`](../src/validation/rtl_equivalence/fixtures/) | External combinational RTL admission with Icarus simulation and Yosys equivalence. |
| [`src/validation/mm0_certificate.rs`](../src/validation/mm0_certificate.rs), [`nix/mm0-certificate.nix`](../nix/mm0-certificate.nix) | Caller-frozen MM0 certificates, subject claim reconstruction, the pinned `mm0-c` checker, and required controls. |
| [`src/semantic_trace.rs`](../src/semantic_trace.rs), [`src/validation/semantic.rs`](../src/validation/semantic.rs) | Versioned semantic traces, budgeted input-witness search, and retained semantic replays. |
| [`src/dataset.rs`](../src/dataset.rs), [`src/dataset/partition.rs`](../src/dataset/partition.rs) | Teacher corpus records plus public feedback, private entropy-derived, and frozen comparison inputs. |
| [`src/build_inputs.rs`](../src/build_inputs.rs) | Copies the crate inputs that self-test and coverage fixtures need. |
| [`src/case_contract.rs`](../src/case_contract.rs) | Strict case contract JSON. |
| [`src/panic_probe.rs`](../src/panic_probe.rs) | Panic scenarios for self-comparison. |
| [`src/self_probe.rs`](../src/self_probe.rs) | Self-comparison probe and native comparison staging. |
| [`src/docs_contract.rs`](../src/docs_contract.rs) | Tests that the guides and the command tree agree. |
| [`tests/docs_cli_contract.rs`](../tests/docs_cli_contract.rs) | Executes the Cargo-built CLI to check documented options, reports, and exit codes. |
| [`src/native_candidate/comparison.rs`](../src/native_candidate/comparison.rs) | Budgeted feedback submissions, final-only scoring, retained sources, and model-free replay. |
| [`nix/`](../nix/), [`.github/workflows/`](../.github/workflows/) | Pinned setup, packages, and CI workflows |

## Execution boundaries

Compiler and generated-program workers use Unix process groups and per-process deadlines.
Captured stdout and stderr each have a one-MiB limit plus a truncation notice.
Commands that stream output to a file use a separate path without that pipe-capture limit.

Storage-aware commands check logical run bytes and filesystem free space.
They do not enforce disk quotas or count every external cache.
See [storage controls](workflows.md#control-run-storage).

Ordinary comparison workers do not provide a security sandbox.
Compiler comparisons execute native code.
Use an isolated environment for untrusted compilers and inputs.
Source-fuzz campaigns compile imported source but do not execute it.
Repair and other optional lanes declare their own [sandbox boundaries](proof-workflows.md#acceptance-and-sandbox).

## Evidence and identity

Runs create new output directories instead of replacing previous evidence.
Replay preserves the input bundle and writes current observations elsewhere.
Reports distinguish references, candidates, tool availability, process failures, and resource stops.
A process exit of zero does not replace the command's structured acceptance checks.

Compiler identities, source snapshots, command archives, and content hashes bind results to their inputs.
Environment hashes preserve configuration identity without disclosure of the original values in those fields.
Source files and raw logs can still contain sensitive data.
Review bundles before public distribution.

The coverage cache uses content identities, filesystem locks, checksums, and atomic publication.
Runs retain independent executable and mapping copies.
Cache reuse therefore does not replace preserved evidence with a mutable shared artifact.
See [coverage cache details](coverage.md#reuse-instrumented-builds).

Native-candidate comparisons use two disjoint input records.
The feedback record retains all original case inputs, including public boundary pairs and switch-label inputs.
The scored record uses operating-system entropy, not the case seed or a prompt-derived seed.
Both identities bind complete case variants, scalar input order, and buffer state.
The evaluator checks expected values directly. It ignores external correctness claims.

The export declares attempt and feedback-call budgets before the first submission.
A private ledger binds the policy identity and retains every submitted source and external metadata.
Each feedback call checks only the feedback record and consumes one attempt.
The final command freezes the last submission before either first-attempt or final scored execution.
The ledger rejects another final command. Replay creates new evidence from retained inputs without a generator.

Only final scoring can request proof admission.
Feedback outcomes, first-attempt scores, final scores, and feedback-call counts remain separate.
Public-input agreement does not count as held-out agreement.
Private files need a separate generator filesystem boundary.
Owner-only evaluator permissions do not isolate processes with the same account.

`runs/`, `.tools/`, `.devenv/`, and build products are local state.
[`.gitignore`](../.gitignore) excludes them from the source repository.
Documentation examples describe new outputs, not evidence supplied with a fresh checkout.

## Claims and limits

| Evidence | What it does not establish |
| --- | --- |
| Matching generated results | Correctness for arbitrary programs in any selected language. |
| Host-native execution | Correctness on another ISA or every hardware implementation |
| Daemon markers | Independent compilation of every linked dependency |
| Finite protocol models | OS correctness, arbitrary schedules, or unrestricted failure recovery |
| Bounded symbolic checks | Every production-sized program or unbounded loop |
| Source-level proofs | Correct native machine code, ABI behavior, or hardware |
| Exact artifact proofs | Universal compiler correctness or behavior outside retained model assumptions |
| Matching build products | Global reproducibility or complete sandbox protection |
| Source coverage gain | A new compiler defect or a proof of semantic completeness |

The case language contains scalar integer operations, branches, bounded loops, and optional fixed-length buffers.
Generated campaigns do not accept arbitrary source programs.
Separate validation commands accept explicit source corpora under their documented contracts.
The project does not reproduce the complete CLIR research framework.

## Technical sources

- [CLIR paper](https://arxiv.org/html/2606.26977): SSA structure, live dependencies, and differential compiler tests.
- [Cranelift](https://cranelift.dev/): IR construction, interpretation, and native compilation.
- [Wasmtime](https://docs.wasmtime.dev/): Cranelift and Winch strategies for Core Wasm.
- [spacewasm](https://github.com/nasa/spacewasm/tree/778a37dd52c37af1a12179f9f7c4aa296c2e60c6): Independent Core Wasm interpretation at a fixed source revision.
- [ra-jit](https://github.com/indexable-inc/ra-jit) and [rustd](https://github.com/DioxusLabs/rustd): compiler daemon integrations.
- [Makepad Relax](https://github.com/makepad/relax/tree/544158264603dbf90994ac47fc97a2636437b656): an independent Rust front end and JIT, compared through a pinned host.
- [rustc_codegen_cranelift](https://github.com/rust-lang/rustc_codegen_cranelift) and [rustc_codegen_gcc](https://github.com/rust-lang/rustc_codegen_gcc): alternate Rust codegen backends.
- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and [llvm-cov](https://llvm.org/docs/CommandGuide/llvm-cov.html): instrumentation and coverage formats.

Proof-specific sources and assumptions appear in [formal verification](formal-verification.md) and [proof workflows](proof-workflows.md).

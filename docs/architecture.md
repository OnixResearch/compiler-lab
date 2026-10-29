# Architecture and trust boundaries

[Documentation index](index.md) · [Comparison workflows](workflows.md)

Compiler-lab combines a deterministic case model, compiler adapters, bounded child processes, and retained execution evidence.
Optional validation lanes add separate models and proof checkers.
They do not convert concrete compiler comparisons into universal correctness proofs.

## Contents

- [Comparison flow](#comparison-flow).
- [Case language](#case-language).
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
    Case --> Emit[Rust, CLIF, C, Wasm, Swift, and Kotlin emission]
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
Each instruction updates an accumulator.
The final result also consumes the second input through rotation and XOR.

| Element | Semantics or boundary |
| --- | --- |
| Values | 64-bit integer words |
| Arithmetic | Explicit wrapping addition, subtraction, and multiplication |
| Bit operations | XOR, AND, OR, masked shifts, arithmetic right shift, and rotation |
| Branches | Equality, unsigned comparison, or signed comparison |
| Loops | Input-dependent iteration count, with a limit no greater than 32 |
| Generator size | 3 through 256 instructions |
| Generated inputs | 116 boundary and seeded input pairs |
| Saved case schema | Schema 1, zero through 256 instructions, and 1 through 128 input pairs |

The generator bounds differ from saved-case bounds because reduction can remove instructions and inputs.
[`Case::validate`](../src/case.rs) checks saved-case limits before execution or emission.
[`evaluator.rs`](../src/evaluator.rs) defines pure instruction execution.
[`integer.rs`](../src/integer.rs) defines shared integer operations.
Kani uses these pure functions under its own [proof bounds](formal-verification.md#kani).

The CLIF builder uses block parameters at branch merges and loop boundaries.
It verifies generated IR before compilation or interpretation.
The Rust emitter uses explicit wrapping arithmetic and masked shifts.
The Wasm emitter creates Core Wasm modules from the same case.

The Swift emitter uses `UInt64`, explicit wrap arithmetic, and bit-preserving signed conversions.
The Kotlin emitter uses primitive `Long` bit patterns and explicit JDK unsigned operations.
Kotlin comparisons use interpreter-only JVM execution in both compiler modes.

Agreement across these paths supplies evidence for the selected inputs, not every possible program.

### C compiler assumptions

The C lane compiles generated source with `-std=c11`.
The source needs exact-width `uint64_t` and `int64_t` types.
Signed comparisons and arithmetic right shifts cast words to `int64_t`.
C11 leaves out-of-range signed conversions and right shifts of negative signed values implementation-defined.

The selected implementation must preserve the low 64 bits during conversion to `int64_t`.
It must extend the sign bit during a negative signed right shift.
These are compiler and target requirements, not a C portability proof.
[GCC documents these integer choices](https://gcc.gnu.org/onlinedocs/gcc/Integers-implementation.html).
For another C compiler, verify its integer rules before you classify a disagreement as a compiler defect.

## Source map

| Location | Responsibility |
| --- | --- |
| [`src/main.rs`](../src/main.rs) | CLI arguments, command dispatch, and exit status |
| [`src/case.rs`](../src/case.rs) | Case data, generation, validation, and text emission |
| [`src/evaluator.rs`](../src/evaluator.rs), [`src/integer.rs`](../src/integer.rs) | Shared reference semantics |
| [`src/engine.rs`](../src/engine.rs), [`src/wasm.rs`](../src/wasm.rs) | CLIF interpretation, native compilation, and Wasm execution |
| [`src/lab.rs`](../src/lab.rs) | Campaigns, observations, bundles, and replay |
| [`src/rust_backend.rs`](../src/rust_backend.rs), [`src/codegen.rs`](../src/codegen.rs) | Rust compiler, daemon, and codegen integration |
| [`src/swift.rs`](../src/swift.rs), [`src/kotlin.rs`](../src/kotlin.rs) | Swift and Kotlin/JVM source emission. |
| [`src/source_backend.rs`](../src/source_backend.rs) | Shared external compiler and execution commands for Swift and Kotlin. |
| [`src/process.rs`](../src/process.rs), [`src/storage.rs`](../src/storage.rs) | Process deadlines, output capture, and storage guards |
| [`src/coverage.rs`](../src/coverage.rs), [`src/guided.rs`](../src/guided.rs) | Fixed coverage and guided selection |
| [`src/coverage_cache.rs`](../src/coverage_cache.rs), [`src/coverage_map.rs`](../src/coverage_map.rs), [`src/coverage_runtime.rs`](../src/coverage_runtime.rs) | Instrumented build reuse, mappings, and live counters |
| [`src/reduce.rs`](../src/reduce.rs), [`src/self_test.rs`](../src/self_test.rs) | Failure reduction and compiler-lab self-comparison |
| [`src/benchmark.rs`](../src/benchmark.rs) | Repeatable component and compiler measurements |
| [`src/validation/`](../src/validation/) | Compiler checks, protocol models, and external proof adapters |
| [`src/validation/relibc.rs`](../src/validation/relibc.rs), [`nix/relibc.nix`](../nix/relibc.nix) | Pinned Linux sysroot and concrete C-library checks. |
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

`runs/`, `.tools/`, `.devenv/`, and build products are local state.
[`.gitignore`](../.gitignore) excludes them from the source repository.
Documentation examples describe new outputs, not evidence supplied with a fresh checkout.

## Claims and limits

| Evidence | What it does not establish |
| --- | --- |
| Matching generated results | Correctness for arbitrary Rust, CLIF, C, Wasm, Swift, or Kotlin programs. |
| Host-native execution | Correctness on another ISA or every hardware implementation |
| Daemon markers | Independent compilation of every linked dependency |
| Finite protocol models | OS correctness, arbitrary schedules, or unrestricted failure recovery |
| Bounded symbolic checks | Every production-sized program or unbounded loop |
| Source-level proofs | Correct native machine code, ABI behavior, or hardware |
| Exact artifact proofs | Universal compiler correctness or behavior outside retained model assumptions |
| Matching build products | Global reproducibility or complete sandbox protection |
| Source coverage gain | A new compiler defect or a proof of semantic completeness |

The generated-case language contains scalar integer operations, branches, and bounded loops.
Generated campaigns do not accept arbitrary source programs.
Separate validation commands accept explicit source corpora under their documented contracts.
The project does not reproduce the complete CLIR research framework.

## Technical sources

- [CLIR paper](https://arxiv.org/html/2606.26977): SSA structure, live dependencies, and differential compiler tests.
- [Cranelift](https://cranelift.dev/): IR construction, interpretation, and native compilation.
- [Wasmtime](https://docs.wasmtime.dev/): Cranelift and Winch strategies for Core Wasm.
- [ra-jit](https://github.com/indexable-inc/ra-jit) and [rustd](https://github.com/DioxusLabs/rustd): compiler daemon integrations.
- [rustc_codegen_cranelift](https://github.com/rust-lang/rustc_codegen_cranelift) and [rustc_codegen_gcc](https://github.com/rust-lang/rustc_codegen_gcc): alternate Rust codegen backends.
- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and [llvm-cov](https://llvm.org/docs/CommandGuide/llvm-cov.html): instrumentation and coverage formats.

Proof-specific sources and assumptions appear in [formal verification](formal-verification.md) and [proof workflows](proof-workflows.md).

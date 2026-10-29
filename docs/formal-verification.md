# Formal verification

[Documentation index](index.md) · [Validation protocols](validation.md) · [Proof workflows](proof-workflows.md)

Topics: [Kani](#kani), [AArch64](#aarch64-artifact-proofs), [Terrane](#terrane), [Statement audits](#statement-audits), [RISC-V](#static-risc-v-proof).

All examples start at the repository root. Use new output directories. Setup and native execution do not establish proof acceptance.
See [validation](validation.md) for compiler protocols, lifecycle controls, and general validation.

## Kani

### Purpose and setup

The optional `kani` lane checks [integer operations](../src/integer.rs) and the shared [evaluator](../src/evaluator.rs).
`Case::expected` uses these evaluator functions. Import `Condition` and `Step` from `compiler_lab::evaluator`. Saved case JSON retains schema 1.

The separate toolchain uses Kani `0.68.0`, CBMC `6.11.0`, and `nightly-2026-08-21`.
The Rust commit is `8925ea358a0f265ca61026aadc7ecc506c545cbe`. The Kani commit is `0d2328a93f0e0ff66132d6bfa1a7d884877cf862`.
It replaces neither the project toolchain nor Miri. The proof crate uses edition 2021.

```sh
nix develop .#validation --command python3 nix/setup-kani.py
cargo build --locked
./target/debug/compiler-lab validate kani \
  --kani .tools/kani/kani-0.68.0/bin/kani-driver \
  --check-lifecycle --timeout-ms 120000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/validation-kani
```

Setup downloads the pinned release into `.tools/kani`, with separate Cargo and Rustup state.
It records `.tools/kani/identity.json`. The lane compares installed files with the pinned SHA-256 archive before proofs.
Use `--kani-bundle` for an explicit archive. [Pins](../src/validation/kani/pins.json) define platform identities.

### Claims and gates

| Group | Harnesses | Domain |
| --- | ---: | --- |
| Wrapping arithmetic, shifts, rotation | 7 | Unrestricted `u64` operands |
| XOR, AND, OR truth tables | 3 | Unrestricted words and bit positions 0 through 63 |
| Scalar instruction | 1 | All operations and unrestricted operands and immediates |
| Branch selection | 1 | All conditions and operation pairs, unrestricted operands, pivots, and immediates |
| Loop execution | 1 | All operations and loop limits 0 through 4 |
| Program composition and final result | 1 | 0 through 4 instructions, with loop limits 0 through 4 |

Production bounds remain 256 instructions and 32 loop iterations. These proofs do not cover every production-sized program.
The [manifest](../src/validation/kani/harnesses.json) records claims and domains.
Manifest and report schema 2 separate structural bounds from unwind bounds.

Loop proofs use a deterministic operation model. Program proofs use a deterministic instruction-transition model.
Each new argument tuple receives an unrestricted `u64` result. Equal tuples retain equal results.
Each cache has eight entries and capacity assertions.

Loop proofs depend on all ten concrete operation proofs. Program proofs depend on scalar, branch, and loop proofs.
Reports disclose `abstraction` and `dependencies`. Acceptance needs every dependency to pass.
Model counterexamples need not reproduce concrete arithmetic. Deliberate counterexample controls use concrete execution.

Loop proofs, program proofs, and the omitted-iteration control use unwind bound six. Other harnesses use two.
Rotation, signed-branch, and omitted-iteration controls must produce counterexamples and concrete playback code.
The insufficient-unwind control must remain `unverified`.
`lane_success` needs fourteen proofs and all four expected controls. Expected negative results are not proofs.

### Evidence and limits

The output retains sources, bounds, identities, raw properties, playback code, commands, and hashes.
`proved` needs the named assertion and complete safety and unwind checks.
Timeouts, storage limits, unsupported constructs, solver errors, and incomplete evidence cannot count as proofs.

Kani, its Rust compiler, CBMC, solver, functional models, and model interpretation remain trusted.
These bounded results do not prove compiler correctness or replace Miri and Stateright.

## AArch64 artifact proofs

### Purpose and setup

`assembly-proof` checks finalized native AArch64 CLIF artifacts through HOL Light and the s2n-bignum ISA model.
Each result concerns one function and one independent mathematical specification. It changes neither comparison lanes nor the pinned RISC-V control.
Capture needs native AArch64. Linux can recheck retained certificates without compiler execution.

Setup needs Nix with flakes, Python 3, initial network access, and a new setup directory.
It authenticates upstream archives and the complete checker closure.
The build declares Bash and patches script interpreters. Linux needs no `/bin/bash` sandbox bind.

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

HOL Light uses `d30e8239887b2348a063f82232a864de1cc2df15`. The s2n model uses `330672965f9ee29eaa27df14c484806d7b8ef0bc`.
The setup pins Nixpkgs to `f205b5574fd0cb7da5b702a2da51507b7f4fdd1b`.

### Exact claim

Capture occurs after JIT finalization.
It retains the complete function buffer, padding, constant pools, address, compiler flags, ISA features, and calling convention.
External relocations receive rejection. Normal native execution does not copy executable bytes.

The independent specification covers wrapping arithmetic, masked shifts, signed comparison, branches, bounded loops, and final rotation/XOR.
It uses no second compiled reference executable. Kani's four-instruction and four-iteration bounds do not apply.

| Element | Required condition |
| --- | --- |
| Code | Exact finalized bytes at the captured address |
| Inputs | All pairs of `u64` inputs in X0 and X1 |
| Stack | 16-byte-aligned SP and a one-MiB modular stack range separate from code |
| Return | Aligned X30 address separate from code and stack |
| Result | X0 equals the independent specification |
| Execution | Total eventual-execution relation closes every reachable path |
| ABI | Preserved registers and SP remain unchanged |
| Memory | Reads stay in code or stack. Writes stay in stack. Event conditions cover transient accesses. |

The theorem quantifies over every initial model state under these retained call preconditions.

### Cases, controls, and reports

Default modes are `none`, `speed`, and `speed_and_size`, with separate results. `--optimization speed` selects one mode.
Use `branch.json` or `loop.json` for control-flow fixtures. Without `--case`, `--seed` and `--size` select generated cases.
`--max-steps` limits proof search, not the input domain. Incomplete execution bounds remain unverified.

Scalar fixtures reside in [operations](../src/validation/assembly_proof/operations/).
Comparison fixtures reside in [conditions](../src/validation/assembly_proof/conditions/).
The [workflow](../.github/workflows/assembly-proof.yml) covers ten scalar, three branch, and one limit-one loop fixture across three modes.
The pinned `none` loop artifact uses UDIV and must remain `unverified`.
The model lacks UDIV and SDIV semantics. Reachable unsupported instructions prevent acceptance.

Each accepted artifact needs two fresh kernel executions and all rejection controls.
Controls cover stale bytes, stale specifications, changed claims, unexpected axioms, wrong results, unsupported instructions, incomplete bounds, and changed or absent evidence.
Do not use historical artifact counts as evidence for the current CLI.

```sh
./target/debug/compiler-lab validate assembly-proof \
  --proofs-root .tools/assembly-proof-checker \
  --recheck runs/assembly-proof-scalar/artifact-0 \
  --check-lifecycle --timeout-ms 600000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/assembly-proof-recheck
```

The recheck uses the preceding retained artifact and a new output directory.
Evidence retains the case, exact bytes, specification, canonical script, assumptions, bounds, identities, raw output, and controls.
The offline validator compares canonical forms before kernel execution.
A success marker, caller launcher, or binary hash cannot authorize admission.
Missing tools, truncated output, resource limits, unsupported behavior, and incomplete evidence produce non-proof outcomes.

The canonical certificate includes the current proof procedure.
A procedure change needs new certificate copies and proof identities. Preserve original reports and evidence.
Only fresh current-checker acceptance counts as a new proof.

### Trust and licenses

The specification, HOL kernel and libraries, OCaml runtime, decoder, ISA model, proof generator, Nix closure, and host remain trusted.
The kernel rejects axioms outside its initial set. No SMT summary can establish acceptance.
The model covers sequential little-endian AArch64 execution, not system exceptions, memory translation, speculation, hardware, or an operating system.
The result does not establish universal compiler correctness.

The [assessment](../src/validation/assembly_proof/assessment.json) records Islaris, Sail, and HOL alternatives and limits.
The [HOL license](https://github.com/jrh13/hol-light/blob/d30e8239887b2348a063f82232a864de1cc2df15/LICENSE) uses two-clause BSD terms. Some files use separate terms.
The [s2n license](https://github.com/awslabs/s2n-bignum/blob/330672965f9ee29eaa27df14c484806d7b8ef0bc/LICENSE) offers `Apache-2.0 OR ISC OR MIT-0`.
Archives retain upstream notices and licenses.

## Terrane

### Purpose and setup

The optional `terrane` lane changes no default compiler lane and imports no proof authority from Terrane.
[Pins](../src/validation/terrane/pins.json) select revision `4848e701cc72788bcf8370e5ee6b0d02517f1500` and the archive SHA-256.
Verus is `0.2026.10.18.7d82994`, commit `7d829946231d6413a398f6e4160cdfe951261dad`.
Runtime builds use `nightly-2026-10-14`, Rust commit `822182db4c4a1827256881d8c7aa685f0bcf2b11`, and pinned native tools.
Supported verifier hosts are Apple Silicon macOS, Intel macOS, and x86-64 Linux.

```sh
nix develop .#validation --command python3 nix/setup-terrane.py
cargo build --locked
./target/debug/compiler-lab validate terrane \
  --check-lifecycle --timeout-ms 300000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/validation-terrane
```

Setup downloads the immutable archive, Nix tools, and locked Cargo dependencies.
It retains tool roots under `.tools/terrane`. Validation uses offline Cargo builds and a new target directory per run.

### Claims and gates

| Surface | Scope |
| --- | --- |
| Arithmetic | Fresh Verus checks for `fold_expr` and a six-operation semantic bridge |
| Provenance | Local predicates over caller metadata, without proof-truth or downstream authority |
| Runtime | Concrete `fold_expr` comparisons with `compiler_lab::integer::apply`, without proof claims |

The bridge covers wrapping ADD, SUB, MUL, and bitwise AND, OR, XOR over unrestricted `u64` operands.
It excludes shifts, comparisons, division, and rotation.
Runtime inputs include boundary pairs and seeded operands. The default is four cases. `--cases` accepts 1 through 64.

The arithmetic crate contains seven upstream modules and an appended bridge. It retains legacy mutable-reference postcondition mode.
The value-based bridge does not extend evaluator proof bounds or establish compiler correctness.
Reports separate frontend acceptance, fresh proofs, and runtime agreement.
Admission needs unchanged source, complete verifier output, exact named-function evidence, and named false-claim rejection.
Arithmetic admission also needs runtime agreement.

Partial, stale, malformed, timed-out, or resource-limited results cannot establish proof success.
`--include-wasm` checks standalone Wasm source in native postcondition mode.
The pinned source fails frontend checks for mutable-reference postconditions.
The report preserves the failure and leaves its proof unverified. It admits no Wasm claim.

### Evidence and trust

Evidence retains the source archive, inventory, inputs, Cargo lock and configuration, tool hashes, commands, diagnostics, and native results.
Bundles retain MPL-2.0 terms and notices. Terrane is not a default crate dependency.
The Nix store, compilers, Cargo dependencies, Verus, bundled vstd, Z3, and host remain trusted.
Metadata cannot replace fresh verification.
These checks establish neither complete Wasm semantics, verifier soundness, release eligibility, nor downstream authority.

## Statement audits

### Purpose and setup

`statement-audit` compares formal statement pairs with frozen references.
It uses SemantEq `f92767000e14d11744580946980cf874324f5d19`, Lean `4.30.0-rc1`, and Mathlib `0c154d67103f74be3a0f2c509f72ccbf5be9f2a7`.
Isolation preserves the global Lean toolchain and repair acceptance policy.
The Lean 4.33 corpus profile is `unsupported`. Cross-version re-elaboration cannot preserve proof identity.

```sh
nix develop .#statement-audit --command cargo build --locked
nix develop .#statement-audit --command python3 nix/setup-semanteq.py \
  --root .tools/semanteq --min-free-mib 256
nix develop .#statement-audit --command python3 nix/statement-audit-smoke.py \
  --lab ./target/debug/compiler-lab --semanteq-root .tools/semanteq \
  --out runs/statement-audit-pilot
```

For selected positive fixtures:

```sh
./target/debug/compiler-lab validate statement-audit \
  --semanteq-root .tools/semanteq \
  --case alpha-renaming --case logical-rearrangement \
  --case definitional-unfolding \
  --timeout-ms 120000 --max-storage-mib 512 --min-free-mib 128 \
  --check-lifecycle --out runs/statement-audit-positive
```

### Immutable statements and acceptance

The [manifest](../tests/fixtures/statement-audit/manifest.json) fixes reference, candidate, and goal roles.
The [corpus map](../tests/fixtures/statement-audit/corpus.json) binds source, contract, harness, module, and every obligation.
Missing, duplicate, or extra obligations receive rejection.
[Reviews](../tests/fixtures/statement-audit/reviews.json) record automated reviewer identity, source hashes, scope, and limits.
They establish neither human approval nor source intent. Translator-generated references remain regression baselines.

Acceptance needs both equivalence directions under the fixed strict profile.
The driver supports restricted search and external pure proof expressions through `--proofs`.
Logical rearrangement needs explicit terms because fixed search does not satisfy its reference-use check.
Unapproved declarations, assumptions, imports, instances, helpers, and executable commands receive refusal.
Allowed transitive axioms are `propext`, `Classical.choice`, and `Quot.sound`.
Only the controlled assumed statement can use the placeholder axiom.

### Reports and limits

Reports separate `proof_status` from `statement_audit`.
Refusal, inconclusive, unsupported, unavailable, timeout, storage limit, and harness error are not success.
Zero process exit cannot replace structured audit success.
A campaign can report `controls_passed: true` while negative cases make `passed` false.
The pilot checks expected negatives without converting them into equivalence proofs.
Controls cover source replacement, stale identity, zero-exit failed audits, and deadline cancellation.

Evidence retains sources, elaborated identities, obligation maps, proof expressions, module closures, tool hashes, axioms, configuration, and raw verdicts.
Relevant input or loaded-artifact changes invalidate the result.
`Session` bounds compilation and search together and retains process-group termination and cleanup evidence.
The [pilot guide](../tests/fixtures/statement-audit/guide.json) supplies input schemas, reviews, continuation commands, licenses, and historical receipts.
Use fresh output to assess the current checker.

The Lean kernel, pinned auditor, Mathlib, isolated build, and trusted formal references remain trusted.
Equivalence proves neither natural-language intent, source execution, machine code, termination, ABI preservation, nor memory safety.
SemantEq, Lean, and Mathlib retain Apache-2.0 notices.

## Static RISC-V proof

### Purpose and setup

`binary-proof` checks the upstream static `exit0` control through Rocq and Linux Process Semantics.
It defines no instruction semantics. Install a supported runtime and get the exact checker image first.

```sh
cargo build --locked
container image pull --platform linux/amd64 \
  ghcr.io/theorem-labs/oss-fuzz-theorems-checker@sha256:cc9ae43a9f4b0dd59d7c8d30727d36e039bfe72a2a9f9c4a99c68e413037e902
./target/debug/compiler-lab validate binary-proof \
  --out runs/binary-proof --fetch \
  --runtime container --runtime-bin path/to/container \
  --timeout-ms 360000 --min-free-mib 128
```

Replace `path/to/container` with the executable. Docker is available through `--runtime docker`.
Use `--proofs-root` instead of `--fetch` to reuse the pinned source bundle.
Use `--binary` for a local copy that matches the pinned 132-byte ELF identity.
The CLI does not accept an arbitrary checker-command option.

### Gates, evidence, and limits

The checker runs without network access in the digest-pinned image.
It checks the exact theorem through upstream `oft.check.check_proof`, then runs upstream positive and negative controls.
The output report binds the binary, statement, source bundle, build configuration, image, model commit, PyYAML dependency, and actual assumptions.
A changed binary or statement receives rejection.

The theorem establishes termination in LPS under its launch, input, memory, and environment premises.
Every execution exits with status 0 or 2. This is not a compiler-correctness proof.

## Sources

- [Kani](https://model-checking.github.io/kani/): bounded Rust verification through CBMC.
- [OSS Verify proofs](https://github.com/theorem-labs/oss-verify-proofs): exact statements, controls, and trust assumptions.
- [Linux Process Semantics](https://github.com/theorem-labs/rocq-linux-process-semantics): the reused RISC-V process model.
- [Formal verification article](https://www.anthropic.com/research/formal-verification): fixed claims, external generation, independent checks, and library reuse.
- [Miri](https://github.com/rust-lang/miri): execution checks under an explicit memory model.
- [Stateright](https://github.com/stateright/stateright): finite-state checks and acyclic eventual-return properties.

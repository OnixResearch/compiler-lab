# Formal verification

[Documentation index](index.md) · [Validation protocols](validation.md) · [Proof workflows](proof-workflows.md)

Topics: [Kani](#kani), [AArch64](#aarch64-artifact-proofs), [Terrane](#terrane), [Statement audits](#statement-audits), [RISC-V](#static-risc-v-proof), [MM0 certificates](#mm0-certificate-admission), [Dafny](#dafny-verification-pilot).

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
Use `--kani-bundle` for an explicit archive.
An absent archive reports `unavailable` and names the path. [Pins](../src/validation/kani/pins.json) define platform identities.

### Claims and gates

<!-- ste-disable paragraph-length sentence-length -->
| Group | Harnesses | Domain |
| --- | ---: | --- |
| Wrapping arithmetic, shifts, rotation | 7 | Unrestricted `u64` operands |
| XOR, AND, OR truth tables | 3 | Unrestricted words and bit positions 0 through 63 |
| Scalar instruction | 1 | Schema 1 operations and unrestricted operands and immediates |
| Branch selection | 1 | All conditions and schema 1 operation pairs, unrestricted operands, pivots, and immediates |
| Switch selection | 1 | Zero through 32 arms, schema 1 operations, and unrestricted labels, operands, and immediates |
| Loop execution | 1 | Schema 1 operations and loop limits 0 through 4 |
| Program composition and final result | 1 | 0 through 4 instructions, with loop limits 0 through 4 |
| Division and remainder guards | 2 | Unrestricted `u64` operands with zero and overflow guards |
| Minimum, maximum, and bit counts | 4 | Unrestricted `u64` operands |
| Narrow operations | 1 | All 22 operations at 8, 16, and 32 bits, with both extensions |
| Operand kinds and masked branches | 2 | All operand kinds, four unrestricted slots, unrestricted masks, and the select hint |
| Schema 2 program and checksum | 1 | 0 through 4 instructions, including save and narrow steps |
<!-- ste-enable paragraph-length sentence-length -->

The division proofs check guard behavior, not the implementation of Rust's division primitives.

Production bounds remain 256 instructions, 32 switch arms, and 32 loop iterations.
These proofs do not cover every production-sized program.
The [manifest](../src/validation/kani/harnesses.json) records claims and domains.

One buffer-program proof covers four instructions and separate buffers of at most sixteen words.
It checks an arbitrary output index, including memory outside the output slice.

Manifest and report schema 4 separate instruction, loop, switch, buffer, and unwind bounds.

Loop and switch proofs use a deterministic operation model.
Program proofs use a deterministic instruction-transition model.
Each new argument tuple receives an unrestricted `u64` result. Equal tuples retain equal results.
Each cache has eight entries and capacity assertions.

Loop and switch proofs depend on all ten concrete operation proofs.
Both schema 1 program proofs depend on scalar, branch, switch, and loop proofs.
The operand and masked-branch proofs depend on all sixteen concrete operation proofs.
The schema 2 program proof also depends on the narrow, operand, and masked-branch proofs.

Reports disclose `abstraction` and `dependencies`. Acceptance needs every dependency to pass.
Model counterexamples need not reproduce concrete arithmetic. Deliberate counterexample controls use concrete execution.

The loop proof and omitted-iteration control use unwind bound six.
The switch and the three program proofs use unwind bound 34.
The population-count proof uses unwind bound 66, and the byte-swap proof uses unwind bound ten.
Every other harness uses unwind bound two.

Rotation, signed-branch, and omitted-iteration controls must produce counterexamples and concrete playback code.
The insufficient-unwind control must remain `unverified`.
`lane_success` needs twenty-six proofs and all four expected controls.
Expected negative results are not proofs.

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
If a configured binary cache does not answer, `--option substituters https://cache.nixos.org` limits substitutes to the public cache and lets the setup finish.
The build declares Bash and patches script interpreters. Linux needs no `/bin/bash` sandbox bind.

```sh
nix develop .#build-system --option substituters https://cache.nixos.org \
  --command python3 nix/setup-assembly-proof.py \
  --out .tools/assembly-proof-checker
nix develop --command cargo build --locked
./target/debug/compiler-lab validate assembly-proof \
  --proofs-root .tools/assembly-proof-checker \
  --case src/validation/assembly_proof/scalar.json \
  --check-lifecycle --timeout-ms 600000 \
  --max-storage-mib 2048 --min-free-mib 128 \
  --out runs/assembly-proof-scalar
```

HOL Light uses `d30e8239887b2348a063f82232a864de1cc2df15`.

The AArch64 model uses owner-authorized s2n PR 277 head `5e2c9de8192c93396847692f7626d8d8ecee958c`.
The x86 model retains `330672965f9ee29eaa27df14c484806d7b8ef0bc`.

The setup pins Nixpkgs to `f205b5574fd0cb7da5b702a2da51507b7f4fdd1b`.

### Exact claim

Capture occurs after JIT finalization.
It retains the complete function buffer, padding, constant pools, address, compiler flags, ISA features, and calling convention.
External relocations receive rejection. Normal native execution does not copy executable bytes.

The fixed `lab_eval.ml` file defines word operations, signed order, branches, switches, bounded loops, buffers, and final rotation/XOR.
Every kernel proves the generated specifications equal to `lab_eval CASE` for all scalar inputs.
The artifact theorem states its result against that fixed definition.
`lab_eval` is the trusted case semantics. The per-case specification text is no longer trusted.
The evidence pins `lab_eval` by its SHA-256 and compares the retained file byte for byte.
The link to the Rust evaluator remains a source review plus the sampled checks. No kernel proof binds the evaluator itself.
A changed `lab_eval` file, a changed case term, or a changed specification is rejected by the controls.

Kani's four-instruction and four-iteration bounds do not apply.

| Element | Required condition |
| --- | --- |
| Code | Exact finalized bytes at the captured address |
| Inputs | All pairs of `u64` inputs in X0 and X1 |
| Stack | 16-byte-aligned SP and a one-MiB modular stack range separate from code |
| Return | Aligned X30 address separate from code and stack |
| Result | X0 equals `lab_eval CASE`. |
| Execution | Total eventual-execution relation closes every reachable path |
| ABI | Preserved registers and SP remain unchanged |
| Memory | Reads stay in code or stack. Writes stay in stack. Event conditions cover transient accesses. |

The theorem quantifies over every initial model state under these retained call preconditions.

### Buffer witness and memory controls

A buffered certificate proves the address premises at one concrete layout as a separate witness.
The witness fixes the code address, the stack pointer, both buffer addresses, and their lengths.
It proves the alignment of both buffers and the disjointness of each pair of input, output, code, and stack ranges.
The layout uses input address 4096, output address 8192, and stack window 0xFFF00000.
`runs/issues-buffer-witness-current-20261106/buffers` retains this evidence.
The fixture passes with two fresh kernels and 35 rejected controls.
The `contradictory-buffer-witness` control places the output inside the stack window while the claim needs it outside.
The kernel rejects that layout, so an unsatisfiable disjointness premise cannot pass the witness.
The `one-byte-short-claim` control narrows the declared output range by one byte with the unchanged artifact.
The kernel rejects it, so the write bound is byte-granular.
`runs/issues-memory-write-current-20261106` retains fresh out-of-bounds read and write controls.
An artifact that reads past the input buffer and one that writes one word past the output buffer are both rejected.
A one-byte store control stays unverified. The pinned model cannot decide a partially overlapping store, and this lane adds no byte-level rule.

### Fixed semantics and specification checks

The canonical certificate retains the fixed semantics, serialized case, source bounds, and both specification forms.
One form uses finite conditional expressions.
The other uses `lab_iter` and the exact input-dependent iteration count.

The fixed `LAB_SCAN_SATURATED` theorem links the forms.
Each stored input also receives a kernel computation against the Rust evaluator result.
Each stored input also receives a closed `lab_spec` value theorem.
The kernel rewrites the retained case sample through the proved all-input equivalence `lab_spec = lab_eval lab_case`.
The value theorem has no hypotheses, and a changed sample names the differing input index.
This check is finite. It covers only the stored input pairs, and it does not prove that the two forms agree on all inputs.
Controls change the semantics, specifications, and expected samples.
These checks do not prove the Rust evaluator itself correct.

Finite computation uses the upstream number, integer, and word conversions.
The signed comparison fixture includes zero, both signed extrema, and maximum unsigned values.
Universal specification checks precede machine decoding.
An unsupported machine artifact can retain specification evidence, but it cannot receive artifact acceptance.

Switch specifications preserve exact 64-bit labels and the default action.
The generated source bounds reject duplicate labels and more than 32 arms.
The [jump-table assessment](../src/validation/assembly_proof/jump-table-assessment.json) records exact native captures and upstream decoder results.

The pinned AArch64 model returns `NONE` for the observed BR and scaled-UXTW LDRSW encodings.
Those artifacts remain `unverified` with a named decoder reason.
Dense and sparse captures receive the same refusal in `none`, `speed`, and `speed_and_size`.
The decoder stops at byte 28 for dense tables and byte 36 for sparse tables.
The lane does not add local instruction semantics.
Byte-binding controls do not establish a dispatch proof when the baseline decoder rejects the artifact.
The named-refusal tests pass: `instruction_masks_do_not_confuse_ret_and_br_or_ldr_and_ldrsw` and `named_reason_needs_exact_upstream_none_marker_and_decode_failure`.
Three admission controls change a table entry, one clamp bound, and the table identity in turn. Each change fails the certificate check before any proof starts, so no tampered table reaches the decoder.
Issue 49 therefore closes as not planned. No pinned model decodes the captured `BR` and scaled-UXTW `LDRSW` sequence, so no dense or sparse table case is proved.

Later source review found extended-address load patches, but no compatible HOL Light dispatch model.
One x86 correction rejects indirect jumps rather than define correct absolute targets.
The [pinned Sail source](https://github.com/rems-project/sail-arm/blob/7d0581642d0e3aaca367bbc5650aca7c53057543/arm-v9.4-a/src/instrs64.sail#L35759-L35854) defines the scaled-UXTW signed load, `BR`, and `CSDB`.
Those definitions do not extend the pinned HOL Light decoder.
No checked translation connects that model to the current termination, ABI, result, and memory-event contract.

The [HOL4 ARM8 source](https://github.com/HOL-Theorem-Prover/HOL/blob/9783a49979c94c401ff8c0e51b2eefae7ea95ae3/examples/l3-machine-code/arm8/model/arm8Script.sml) also defines signed register-offset loads and register branches.
The examined ARM8 tree has no configured article package target.
The published OpenTheory `arm-model-1.1` package contains the separate ARM model, not ARM8.
That source review ran no ARM8 export or kernel import.
No checked state or event connection follows from the generic importer.

A guarded local build exports the three retained decode theorems as OpenTheory articles.
The unchanged public HOL Light reader now [imports all three](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-independent-import-20261104.json) with zero hypotheses.
It discharges 36,996 dependency occurrences and preserves the exact ambient three-axiom baseline.
The import uses the original list type and constructors, not an assumed host-type correspondence.
The first acceptance covers decoding only.

These imports use [gilith/hol-light f3f1319](https://github.com/gilith/hol-light/blob/f3f131963f2298b4d65ee5fead6e986a4a14237a/fusion.ml).
Artifact certificates use [jrh13/hol-light d30e823](https://github.com/jrh13/hol-light/blob/d30e8239887b2348a063f82232a864de1cc2df15/fusion.ml).

Theorem values do not cross these sessions.
The artifact lane uses the same kernel binary for both fresh acceptance rounds, not two implementations of the logic.

The imported HOL4 FCP word type differs from the s2n word type.
A register and PC correspondence needs a proof that relates their numeric values.

A later [independent import](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-execution-import-20261104.json) checks conditional instruction execution for all three retained encodings.
The reader discharges 49,536 dependency occurrences and preserves the exact three-axiom baseline.
Each path has zero open hypotheses. All explicit instruction-state premises remain.
The CSDB encoding follows the upstream hint/NOP path. This result does not prove barrier events.

A [concrete table import](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-table-dispatch-import-20261105.json) checks all nine retained table entries and the four original dispatch transitions.
It proves the selected target PC and unchanged fragment memory under explicit original-model premises.
The kernel checks 66,366 dependency occurrences with zero open hypotheses and the unchanged ambient three-axiom set.

The [native prefix proof](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-prefix-dispatch-import-20261105.json) covers both exits and preserves seven exit-state fields.
It composes the direct-branch and bounded-index dispatch paths under explicit original-model premises.

The earlier normalized import accepts nine more source roots, then reaches 8 GiB at the `w2w`-to-FCP conversion.

The [ordered continuation](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-prefix-continuation-20261105E.json) closes the conditional `write'SP` equation.
It accepts twenty-five prefix dependency packets and ten index-support theorems with the same three-axiom baseline.

The original bound theorem then reaches the 8 GiB sampled memory limit.
Independent prefix import and complete dispatch composition remain unproved.
These results do not establish semantic rejection.


The artifact-state, memory-event, ABI, return, and `lab_eval` connections remain unproved.

The [original HOL4 runtime query](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-state-interface-20261104.json) reports no event-list field in `arm8_state`.
Its `Mem` function returns a word and state. Its `Run` and `Next` functions return state.
The retained artifact theorem separately needs an event list and `memaccess_inbounds`.

### UDIV model routes

The [UDIV route record](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/hol4-arm8-udiv-20261105/result.json) retains the exact `0x9ace0822` decode and unsigned execution export from HOL4.
Both native theorems have zero hypotheses and retain the `DISK_THM` provenance.
The logging reader stops at a dimension dependency.

The stock-kernel reader port compiles and proves the raw-zero induction prerequisite.
Its prelude discharges 35 dependencies, then stops at the imported transitive-closure prerequisite.
The three axioms stay unchanged.
The prelude gate prevents UDIV replay.

A separate stock-kernel check proves the `TC` characteristic theorem with zero hypotheses.
It does not establish the imported closure interpretation or admit UDIV.

[s2n-bignum PR 277](https://github.com/awslabs/s2n-bignum/pull/277) head `5e2c9de` proves the exact UDIV decode in the stock kernel.
The owner selects route A and authorizes that unmerged head as the AArch64 model.
The selection preserves the `ensures arm` claim.

The PR was closed without merge because UDIV is not constant time.
This lane makes no hardware timing claim.

The selected model uses `armevent` and lacks the newer event-bound proof helpers.
The lane instantiates the upstream memory-bound predicate on that event type.

It adds no ISA definition, type alias, or alternative step relation.
The x86 model pin stays unchanged.

The proof driver converts signed multiply-subtract expressions with upstream word rules.
It proves quotient-remainder identities for every 64-bit word and every natural divisor.
These rules expose the bounded loop count without changes to the ISA.

Route B remains an unselected alternative.
It needs article replay in the artifact session and a proved numeric register/PC correspondence.
It would also change the `ensures arm` claim.

The stock-kernel audit rejects swapped source registers, SDIV, a changed instruction word, and an open hypothesis.
Both fresh artifact checks need its exact baseline and completion markers.
Loop-none passes the unchanged artifact claim with two fresh kernels and all 32 controls.
Route B controls remain blocked by the failed imported baseline.

The [route A proof record](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/assembly-route-a-20261106/result.json) retains captured bytes, canonical scripts, process output, and archive hashes.
Restore `loops.tar.gz` in a new directory.
Use `--recheck <directory>/capsule/artifact-0` with the authenticated setup.
The archive replay passes two fresh kernels and all 32 controls without case compilation.
Replay needs the pinned Nix checker closure.

The archives also retain earlier timeouts and failed proof attempts.
Those records do not count as accepted artifacts.

### Invariants, contracts, and external tactics

Supported add-loop shapes use a kernel-checked invariant instead of complete machine execution expansion.
The invariant preserves the accumulator, iteration state, ABI frame, return state, and memory events.
The search bound applies to each finite proof block.

Composed-loop closures stop at the first open obligation.
A wrong invariant counts as rejected only after the kernel proves the negation of that obligation.
The proof must have no hypotheses and must preserve the original axioms.

Identity-bound markers connect that refutation to the current artifact.
A separate control must preserve an unproved result for a non-refutable obligation.
Timeouts and open obligations alone do not count as invariant rejection.

Production loop limits remain unchanged.
Unsupported shapes retain explicit non-proof results.

`runs/issues-invariant-current-20261106/loop-24` retains a fresh invariant admission.
It passes with machine fuel 4096, two fresh kernels, and 34 rejected controls.
The controls reject a wrong loop invariant, a non-equivalent recursive specification, a changed specification, and a changed sample.

The [24-loop fixture](../src/validation/assembly_proof/loop-24-over-4096.json) passes retained-certificate admission with machine fuel 4096.
The selected-model run uses the existing 1800-second CI kernel limit.
It completes two fresh kernels and rejects all 33 controls.
The earlier 600-second run remains a timeout, not a proof rejection.
Earlier-model evidence records 5307 model instructions for `x = 1, y = 31`.

A case can contain `contract.precondition`, `contract.predicate`, and parsed proof actions.
The kernel proves the property about `lab_eval`.
A fixed composition rule transfers it to the exact artifact theorem without removal of its execution or memory assumptions.
The composed theorem therefore depends on the fixed `lab_eval` semantics from the previous section and on the same machine-model trust boundary as the artifact theorem.
`runs/issues-contract-current-20261106` retains fresh range and parity contracts.
Each passes with two fresh kernels and 35 rejected controls.
The controls reject a false contract with a named failing proof and reject a contract proof that skips the composition.
The parity contract uses the reviewed `BIT_WORD_XOR_ALT` and `BIT_WORD_0` rewrite proposal.
The range contract replay passes from the retained proof script and composition.

See the [range](../src/validation/assembly_proof/contracts/scalar-case.json) and [parity](../src/validation/assembly_proof/contracts/xor-case.json) examples.
`--supplement FILE` accepts bounded JSON tactic actions and proved lemmas, not arbitrary OCaml.
The application-obligation catalog reuses this machinery for its composition record.
The `scalar-case` fixture passes in all three optimization modes with 35 controls per mode, and the retained evidence rechecks in a separate pass.
The scalar fixture is not an obligation kernel, and both the catalog and this section say so.
The receipts sit under [validation/assembly-evidence](../validation/assembly-evidence/scalar-composition.json).
An absent supplement, case, or contract file is an invalid argument, and the lane reports exit `2` before any proof run.
External metadata gives no proof authority.

The grammar cannot add axioms, definitions, specifications, or claims.
`remaining-goals.json` identifies the case, artifact, checker, assumptions, stage, and goal.

Use `--recheck ROOT --supplement FILE` to propose a proof for retained bytes.
The checker preserves the original bundle in `proposal-base` and changes only the parsed supplement.
It retains the result without that supplement separately.

Acceptance still needs two fresh kernels, the unchanged axiom set, and every rejection control.
Offline replay checks the same evidence and makes no model call.

The declared tactic vocabulary also names `contained` and `discharge_memory_inbounds`.
They run only the reviewed `CONTAINED_TAC` and `DISCHARGE_CONCRETE_MEMACCESS_INBOUNDS_TAC` scripts.
An external generator reaches the lane through `native-candidate --supplement FILE`, and through `validate assembly-proof --supplement FILE`.
The generator stays untrusted. The kernels, the axiom audit, the claim comparison, and the controls form the acceptance boundary.

`runs/issues-spec-check-current-20261106` retains the scalar, branch, and loop passes.
Each pass has two fresh kernels, 33 or 34 rejected controls, and one closed `lab_spec` value theorem per stored input.
A changed specification reports the differing input, for example `lab_spec (word 0) (word 0) = word 0`.
The scalar offline replay passes from the retained certificate.

`runs/issues-supplement-current-20261106` retains a fresh set.
An external scalar artifact reports four structured remaining goals, each with its stage, case, artifact hash, checker identity, assumptions, and goal term.
A `machine-final` `contained` proposal does not close those goals.
The goals require a memory-range change and not another tactic, so they stay unproved.
The `buffers` case with the same proposal passes with two fresh kernels and all 32 controls.
The controls reject the extra-axiom, changed-claim, changed-specification, and OCaml-escape proposals.
Its offline replay passes from the retained supplement without an emitter or model call.

### Buffer memory claim

Buffered calls add separate input and output pointers in X2 and X3.
The theorem fixes the retained input contents and initially zero output words.
It states every final output word through `lab_eval_output`.

It does not quantify over arbitrary input-buffer contents.
Code, stack, input, and output regions must satisfy the retained `nonoverlapping` preconditions.
Reads stay within code, stack, and input.

Writes stay within stack and output.
The `MAYCHANGE` frame excludes all other caller memory.

A native output-buffer read can match sampled values but still fail the memory claim.
The proof-enabled native smoke checks this distinction with the retained output-read fixture.
The pinned kernel proves an access violation for each boundary fixture.
The smoke retains the captured bytes, fixed semantics, exact counterexample statement, and process records.
The proofs eliminate verified concrete call preconditions.

They quantify over scalar inputs for the fixed buffer state and addresses.
The write proof allows 16 output bytes in its execution frame.
Its violated access specification still allows only eight bytes.
Timeouts and unclosed counterexamples remain unverified.

Calls, heap allocation, and aliasing buffers remain unsupported.

### Cases, controls, and reports

Default modes are `none`, `speed`, and `speed_and_size`, with separate results. `--optimization speed` selects one mode.
Use `branch.json` or `loop.json` for control-flow fixtures. Without `--case`, `--seed` and `--size` select generated cases.
`--max-steps` limits proof search, not the input domain, and defaults to `4096`. Incomplete execution bounds remain unverified.

Scalar fixtures reside in [operations](../src/validation/assembly_proof/operations/).
Comparison fixtures reside in [conditions](../src/validation/assembly_proof/conditions/).
The [workflow](../.github/workflows/assembly-proof.yml) covers ten scalar operations, three branch conditions, signed boundary inputs, and limit-one loops across three modes.
A bounded pull-request job proves the `scalar.json` fixture and rechecks its three certificates.
The full matrix stays manual.

The selected-model matrix index named `issue51-route-a-matrix-20261106` completes all 42 fixture and mode slots.
Each slot binds one capsule identity, two fresh kernel runs, and 32 rejected controls.
The index records 84 kernel runs and 1344 rejected controls.
The arithmetic and branch agents kept separate indices. This index adds them unchanged.

The [published matrix archive](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/assembly-route-a-20261106/matrix-manifest.json) retains the reports, command records, and capsule inputs.
Raw kernel transcripts stay local. The manifest keeps their digests.

Two `shr` rows use separate capsule checks.
The indexed commands reached the 3600-second shell deadline.
Those checks reuse the exact retained artifact without case compilation.
An interrupted attempt without a CLI report does not count.

The selected AArch64 model defines UDIV for the `none` loop artifact.
The canonical check proves that artifact, not only its decode.

Reachable unsupported instructions still prevent acceptance.

Each accepted artifact needs two fresh kernel executions and all rejection controls.
Controls cover stale bytes, stale specifications, changed claims, unexpected axioms, wrong results, unsupported instructions, incomplete bounds, and changed or absent evidence.
Do not use historical artifact counts as evidence for the current CLI.
Controls recognize their named OCaml failure even when the printer wraps the exception across lines.
Unrelated text and incomplete exception values cannot establish a control rejection.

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

The fixed case semantics, HOL kernel and libraries, OCaml runtime, decoder, ISA model, canonical checker, Nix closure, and host remain trusted.
The kernel rejects axioms outside its initial set. No SMT summary can establish acceptance.
The model covers sequential little-endian AArch64 execution, not system exceptions, memory translation, speculation, hardware, or an operating system.
The result does not establish universal compiler correctness.

The [assessment](../src/validation/assembly_proof/assessment.json) records Islaris, Sail, and HOL alternatives and limits.
The [HOL license](https://github.com/jrh13/hol-light/blob/d30e8239887b2348a063f82232a864de1cc2df15/LICENSE) uses two-clause BSD terms. Some files use separate terms.
The [s2n license](https://github.com/awslabs/s2n-bignum/blob/5e2c9de8192c93396847692f7626d8d8ecee958c/LICENSE) offers `Apache-2.0 OR ISC OR MIT-0`.
Archives retain upstream notices and licenses.

## Lean compiler and kernel lane

The `lean` lane emits each case as a Lean 4 file over `UInt64` and evaluates it in three ways.
The conformance corpus also carries one application obligation: the capped-sum theorem in `application-saturating.lean`.
Its positive case is accepted by the official export and Nanoda, and its type mutation is rejected by both.
A second application case proves the slice-range branches: a fitting end, the wrap sentinel, and the over-bound sentinel.
`lean-kernel` proves one theorem per input by ordinary kernel reduction, with no `native_decide`.
`lean-interp` runs the same file through `lean --run`.
`lean-native-O0` and `lean-native-O2` compile it with `leanc` and run the executable.
The lane pins Lean 4.33.1 and records the `lean`, `lake`, `leanc`, and C compiler identities.
Each stage reports its outcome against the model, and a mismatch names the stage, the input index, the word index, and the expected and observed values.
Interpreter or native disagreement with the kernel result is a Lean compiler finding.
A retained run named `issues-lean-current-20261106` holds three seeded cases with all four stages passing. Runs live under gitignored local state.
`runs/issues-lean-boundary-current-20261106` shows kernel reduction agreeing with the model at `0`, `1`, the sign bit, and `u64::MAX` for shift amounts `0`, `63`, `64`, `127`, and `u64::MAX`.
The same run shows that the kernel rejects an unmasked shift and an output-only fault, so the kernel stage is live.
`runs/issues-lean-missing-current-20261106` shows that an absent Lean toolchain reports `unavailable` for every stage.
The lane does not emit a Lasm Wasm stage, because Lasm publishes no ABI for this probe and no archive to pin.
Kernel agreement on concrete inputs does not verify the Lean compiler.

The optional [interpret model runner](../validation/interpret_model/run.py) checks a line-pinned Lean model of ten scalar operations.
It takes edge pairs and a seeded random stream, then gets each interpreter result through `compiler-lab worker --mode interpreter`.
The model records 25 source-line pins in `src/integer.rs` and `src/engine.rs`.
The [receipt](../validation/interpret_model/receipt.json) records 5,120 vectors, 40 worker runs, no disagreement, and a failing control.
A pass is concrete differential agreement, not a proof about the interpreter.

The optional [Lean session adapter](../validation/lean_session/run.py) keeps immutable tactic states for one frozen theorem.
Each step materializes the challenge and runs Lean 4.33.1 on a cold file.
The adapter rejects `sorry`, extra axioms, a wrong step, a changed statement, a missing theorem, malformed proposals, and timeouts.
It exposes inspect, backtrack, and cancel operations.
A branch check proves that a failed child cannot change its sibling.
A cancelled state, a closed session, and a restarted session reject stale state identities.
The [receipt](../validation/lean_session/receipt.json) records the transcript, accepted source, cold replay, and controls.
A pass is one checked theorem, not a proof-search service or a REPL claim.

The optional [Lean REPL adapter](../validation/lean_repl/run.py) uses the pinned community REPL at `v4.33.0`.
It creates one sorry state, applies the tactic sequence, branches from the shared state, pickles and unpickles the state, and rejects a stale state after restart.
The materialized source is cold-checked with Lean 4.33.0 and the printed axioms.
The [receipt](../validation/lean_repl/receipt.json) records the transcript, pickle hash, branch outcomes, and controls.
The pickle is a derived artifact.
The cold adapter above remains the no-REPL profile.

## Aeneas Rust to Lean stage

`validate pipeline --aeneas PATH` translates the same Charon LLBC that Eurydice consumes into Lean with Aeneas.
It then evaluates the translated `compiler_lab_probe` on every case input in two ways.
The `aeneas-lean-eval` backend uses Lean's evaluator.
The `aeneas-lean-kernel` backend proves a kernel-checked equality with the case expectation for each input.
Reports record the Aeneas version and BLAKE3, the Lean and Lake BLAKE3 values, the generated Lean hash, and the extraction stages.
An extraction failure reports `unsupported` and stays separate from a value mismatch.
A retained run named `issues-aeneas-current-20261106` holds that evidence. Runs live under gitignored local state.
The seeded case passes with `aeneas ab34bd2` and Lean 4.35.0, and every input matches the case expectation on both backends, the rustc build, and the two Eurydice C builds.
The deliberately wrong kernel expectation is rejected, so the kernel observation is live.
`runs/issues-aeneas-missing-current-20261106` shows that an absent Aeneas binary reports `unavailable`, while the rustc and Eurydice observations still match.
Agreement on concrete inputs is not a proof that the translation is correct.

## Wasm interpreter lane

The Wasm lane selects three engines: the Wasmtime `cranelift` and `winch` code generators and the spacewasm interpreter.
spacewasm is pinned at `778a37dd52c37af1a12179f9f7c4aa296c2e60c6` and runs the same emitted module through its own decoder, validator, and fixed-width IR.
The report records the engine, that pin, the strategy, and `interpreter_execution`.
A retained run named `issues-spacewasm-current-20261106` holds that evidence. Runs live under gitignored local state.
Four generated cases pass under all three engines.
Only `Finished` with one `i64` result counts as success.
`OutOfFuel`, `Trap`, `Pause`, and decode or validation failures report a failure and never fall back to another engine.
An absent spacewasm build reports `unavailable` and selects no substitute engine.
This lane shows interpreter execution only. It makes no compiler, artifact, or proof claim.

## x86-64 artifact proofs

The same command also captures native Linux x86-64 artifacts under the System V ABI.
It uses the pinned s2n-bignum x86 model and the same fixed `lab_eval` semantics.
Capture disables BMI2 and records `has_bmi2=0` in `isa_flags`.
Ordinary native compilation keeps its existing feature policy.

The theorem reads its return address from the stack and returns with RSP increased by eight.
It preserves the ABI registers and restricts memory events to the declared regions.
Buffered claims also exclude the return slot from input and output regions.
Windows conventions remain unsupported.

Loop-count splits apply only when decoded execution rules contain `JUMP`.
A straight-line wrong-result artifact still receives the concrete result check.

The model lacks `DIV`, `IDIV`, `RORX`, `SHLX`, `SHRX`, and `SARX`.
The `none` loop artifact remains unverified at `DIV`.
Any other reachable unsupported instruction also prevents acceptance.

The pinned indirect-register jump rule does not model the captured 64-bit absolute jump.
Its decoded operand reads `ARB`, and execution adds that value to RIP.
The [x86 table assessment](../src/validation/assembly_proof/x86-jump-table-assessment.json) records the exact kernel rules.
The current public head retains the same decoder and execution source blobs.
These table artifacts remain `unverified`.
The lane adds no local ISA rule.

The model describes sequential little-endian execution, not hardware, operating systems, exceptions, speculation, or memory translation.

## Verus source and rustc artifacts

`verus-artifact` checks one emitted function with pinned Verus, then compiles its executable source with rustc for AArch64.
A malformed `--case` file records an error that names the file.
An absent `--case` file records the same kind of error with exit `1`.
The source map removes ghost declarations and the named return binder.
It preserves the executable source bytes.
Object admission rejects relocations, extra code sections, and extra function ranges.

Use the AArch64 and Terrane setup commands first.
The default fixture proves an XOR property.
The command retains Verus results, source correspondence, object bytes, hashes, and HOL evidence.

```sh
./target/debug/compiler-lab validate verus-artifact \
  --proofs-root .tools/assembly-proof-checker \
  --verus-root .tools/terrane/nix-verus \
  --case src/validation/verus_artifact/xor.json \
  --timeout-ms 600000 --out runs/verus-artifact-xor
./target/debug/compiler-lab validate verus-artifact \
  --proofs-root .tools/assembly-proof-checker \
  --recheck runs/verus-artifact-xor \
  --timeout-ms 600000 --out runs/verus-artifact-recheck
```

Verus proves the source postcondition and its stored specification samples.
HOL independently proves the exact bytes against fixed `lab_eval`.
The XOR fixture also has a HOL source-property theorem and an artifact composition theorem.
The general link between the Verus specification and `lab_eval` remains reviewed, not proved.
The report names this boundary as `semantics_link`.
A Verus artifact pass names its result, and a refusal ends with one full stop.
A retained run named `issues-verus-artifact-current-20261106` holds that evidence. Runs live under gitignored local state.
The XOR fixture passes with the retained Verus result and the HOL proof of the exact object bytes.
The three controls reject a Verus-rejected source, bytes from a different source, and a Verus specification that disagrees with `lab_eval`.
The replay passes without rustc or Verus.
The evidence ties the source, erased source, object, function bytes, and HOL theorem hashes to one bundle.

Attached contracts support the exact XOR parity, unsigned result range, and false predicates with the existing true precondition.
Other predicates or preconditions fail before source emission.
Capture and replay preserve the full selected contract, including its HOL proof actions.
Buffers remain unsupported in this Verus profile.

Admission needs two fresh HOL kernels and all artifact rejection controls.
It also rejects a false source postcondition, bytes from different source, and a specification that disagrees with `lab_eval`.
Offline replay checks retained source and object identities, then repeats the HOL proofs without rustc or Verus.
This lane does not verify rustc, Verus, Vermilion, or a universal cross-prover bridge.

## Terrane

### Purpose and setup

The optional `terrane` lane changes no default compiler lane and imports no proof authority from Terrane.
[Pins](../src/validation/terrane/pins.json) select revision `4848e701cc72788bcf8370e5ee6b0d02517f1500` and the archive SHA-256.
The crate vendors the upstream `nix/verus.nix`, and a second pin holds its SHA-256.
A unit test compares the two, so evaluation reads that expression without a store path.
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

The default `--timeout-ms 30000` stops the runtime stage with `Required evidence is absent: runtime timeout, raise --timeout-ms`.
A Terrane detail ends with one full stop.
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
A failing report names each missing stage in its detail, such as `runtime timeout`.
A failing RISC-V report names the first failing artifact in its detail.
An absent `verus-artifact --verus-root` reports `unavailable` and names the path.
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
The command's Lean 4.33 corpus profile remains `unsupported`. The 4.33 port below is a separate compatible profile. Cross-version re-elaboration cannot preserve proof identity.
The [4.33 port](../validation/semanteq_433/receipt.json) applies a one-line `addDeclCore` patch and builds SemantEq and its executable on Lean 4.33.0.
The exact-match fixture passes, and the changed-quantifier fixture stays inconclusive.
The 4.33 audit driver passes both directions on a supplied-proof logical-rearrangement fixture.
The repair-corpus final assertion passes both directions.
The saturating-counter application obligation passes both directions.
A changed final assertion, a missing second direction, and an extra assumption are refused.
The 4.30 audit profile stays in place.

```sh
nix develop .#statement-audit --command cargo build --locked
nix develop .#statement-audit --command python3 nix/setup-semanteq.py \
  --root .tools/semanteq --min-free-mib 256
nix develop .#statement-audit --command python3 nix/statement-audit-smoke.py \
  --lab ./target/debug/compiler-lab --semanteq-root .tools/semanteq \
  --out runs/statement-audit-pilot
```

`--case` needs an identifier from the statement-audit corpus manifest.
An unknown identifier reports `Unknown fixture` and names the manifest remedy.
For a repair corpus check, use `--fragment repair-corpus` or supply both `--generated-case` and `--original-source`.
If you also supply `--case` or `--proofs`, the command reports `harness_error` and exits with code `1`. No control runs.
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
An absent `--proofs` file records an error that names the path, with exit `1`.
A malformed `--proofs` file records an error that names the file.
Each supplied term needs a non-whitespace character. An empty or whitespace-only entry gives `harness_error`, not `refusal`, and cannot satisfy a negative control.
The checker preserves whitespace around a nonblank term.
The diagnostic names the file and the proof direction.
The command checks the supplied `fixture_blake3` against the selected fixture before it reads the SemantEq setup.
A stale hash gives `harness_error` and exit code `1`, even if SemantEq is absent.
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
An upstream proof-audit `ERROR` gives `harness_error`, not a proof refusal. It cannot satisfy a negative control, even if the other direction reports `FAIL`.
The case reason names the direction and the first available diagnostic. The native report retains the full error record.
If the native driver cannot write a proof fixture, it exits with code `1` and names the path.
The case reports `harness_error`, even if the driver already refused the other direction. This error cannot satisfy a negative control.
Controls cover source replacement, stale identity, zero-exit failed audits, and deadline cancellation.

`PASS` can report warnings but no failure reasons. `FAIL` needs at least one reason, and each reason must contain text other than whitespace.
`SKIP_SORRY` must not report warnings or failure reasons. Contradictory diagnostics give `harness_error` and cannot satisfy a negative control.

For a refusal without a separate `refusals` entry, the case `reason` names the first `FAIL` or `SKIP_SORRY` verdict and its direction.
For `FAIL`, it includes the first native failure reason.

Use the [result schema](../tests/fixtures/statement-audit/result.schema.json) to check `report.json`.
A final storage diagnostic in `detail` needs both `storage_error` and `outcome`. A schema-1 report can omit `detail`.
A report with `storage_error` cannot claim `passed: true` or `outcome: "pass"`.

Evidence retains sources, elaborated identities, obligation maps, proof expressions, module closures, tool hashes, axioms, configuration, and raw verdicts.
Relevant input or loaded-artifact changes invalidate the result.
A search request needs a native search result even if search finds no proof.

A completed implication search needs its duration, both elaborated statements, their comparison, and both direction records.
A timeout can occur before either direction has a result.
`Inconclusive` means neither direction closed, and `EquivalentRestricted` means both closed.
`LikelyTooWeak` means only `ref_to_cand` closed, and `LikelyTooStrong` means only `cand_to_ref` closed.
Missing or contradictory evidence gives `harness_error` and cannot satisfy a negative control.

`ExactMatch` and `DefEq` select `antecedent` for both directions.
Other search verdicts select only closed directions with `anteUsed: true` and a nonempty proof without `[truncated]`.
Each selected direction needs exactly one verdict or refusal. A direction without a selected term must not report either.
A search fixture uses the selected term after the driver replaces `SemantEqRef.reference` and `SemantEqCand.candidate` with `antecedent`.

For explicit proof terms, `search` must be `null`. Each direction needs one verdict or refusal.
A direction with a verdict must report its exact requested term. Record order does not matter.
A mode or term mismatch gives `harness_error`, not a proof refusal.

A native verdict or refusal needs a regular proof file in the case directory. The name must match the direction: `ref_to_cand.lean` or `cand_to_ref.lean`.
The file must match the frozen header, the antecedent and goal for that direction, and the selected proof byte for byte.
For a verdict, `verdict.file` must name this exact path and `fixture` must match the file contents.
A missing file or a mismatch gives `harness_error` and cannot satisfy a negative control.

Each proof direction must list every direct import from the frozen manifest. This rule also applies if the other direction has no proof.
The two audited proof directions must list the same imported module names. The list order can differ.
A missing direct import or a difference between the sets of names gives `harness_error`, not a proof refusal.
`Session` bounds compilation and search together and retains process-group termination and cleanup evidence.
The [pilot guide](../tests/fixtures/statement-audit/guide.json) supplies input schemas, reviews, continuation commands, licenses, and historical receipts.
Use fresh output to assess the current checker.

For each native case, use `evidence_blake3` in `report.json` to check the BLAKE3 hash of `evidence.json`.
Then use `kernel_rechecks_blake3` in `evidence.json` to check `kernel-rechecks.json` in the same directory.
The field is `null` if the case wrote no kernel receipt. Older schema-1 evidence can omit the field.

Two independent Lean checkers, the official export replay and Nanoda, must accept each Lean result that compiler-lab marks as accepted.
The checkers, the pinned auditor, Mathlib, the isolated build, and trusted formal references remain trusted.
No single Lean kernel is a trusted component on its own.
The gate exports each accepted closure and replays it with both checkers, and each checker records its identity, verdict, time, and peak memory.
A positive verdict from both checkers is necessary for acceptance.
Each success line from Nanoda or the official export checker must give a positive declaration count in decimal digits.
The count must fit in an unsigned 64-bit integer. Without a valid count, exit code `0` gives a checker verdict of `error`, not `rejected`.
The producer must print `replaying <module> with --fresh` on one stdout line for the requested module.
Without that line, the producer verdict is `error`, not `accepted` or `rejected`. Timeouts and storage stops keep their own verdicts.
Checker disagreement sets `checker-disagreement` and blocks acceptance, separately from `proof-failure`.
If producer replay exceeds its deadline after both independent checkers accept, the kernel receipt and case report `timeout`, not `refusal`.
A producer storage stop reports `storage-limit` in the kernel receipt and `storage_limit` in the case.
The case maps `producer-replay-failure` and `invalid-control-failure` to `harness_error`.
If both directions fail, the case selects checker disagreement first, then an incomplete check, then a proof refusal.
The reason names the first direction with the selected priority.
Every run must also reject the same invalid controls with both checkers, so a checker that accepts a bogus proof cannot pass.
The invalid controls cover the Arena test and the published bug-hunt proofs for lean4 PR 14576, PR 14613, PR 14616, PR 14806, and PR 14807.
A retained run named `issues-46-statement-current-20261106` covers a statement-audit fixture, and `issues-46-repair-current-20261106` covers a repair corpus case.
Both closures and the repair proof are accepted by the official export replay and by Nanoda, with no disagreement, and both checkers reject every required invalid control.

Independent checker verdicts need complete stdout and stderr captures.
Each pipe has a one-MiB bound.
An incomplete capture cannot accept a proof or qualify an invalid control.
It reports `error` unless a native timeout or storage stop takes precedence.
A complete capture at the byte bound remains eligible.
The report retains process records and completed resource observations.

Each checker stream also needs explicit UTF-8 evidence before text classification.
Invalid bytes or unknown encoding report `error` and cannot qualify proof acceptance or invalid-control rejection.
A genuine UTF-8 replacement character remains eligible.
Native timeout and storage outcomes retain precedence.

Each Nanoda record binds the generated configuration path, SHA-256 digest, and original settings.
Before admission, the lane checks regular-file type and exact configuration bytes.
Changed, missing, or nonregular configurations report `error` and an unverified axiom audit.

The record retains the checker verdict as `observed_verdict` after an integrity failure and preserves its process observations.
Same-byte rewrites remain eligible.
A native timeout or storage stop retains its outcome and an unverified axiom audit.
On Unix, the configuration check uses nonblocking mode and refuses final symbolic links.
These boundary checks do not establish atomic execution identity.

Each lane records its pinned Lean toolchain and the kernel soundness fixes that the pin lacks:

| Lane | Pin | Missing fixes |
|---|---|---|
| statement-audit | `v4.30.0-rc1` | PR 14576, PR 14577, and all of v4.33.0 and v4.33.1 |
| RISC-V current proofs | `v4.29.0` | PR 14576, PR 14577, and all of v4.33.0 and v4.33.1 |
| Vermilion repair | `v4.33.0` | PR 14807, PR 14843, PR 14806, and the v4.33.1 GMP and runtime fixes |
| Lean comparison lane | `v4.33.1` | None of these |
| Aeneas | `v4.35.0` | None of these |

SemantEq and Sail keep `v4.30.0-rc1` and `v4.29.0` because their pinned libraries need those toolchains.
The Vermilion checkout pins `v4.33.0`, so repair evidence is marked as below `v4.33.1`.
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
Supply exactly one of `--fetch` or `--proofs-root`.
An absent pair exits `2` before the run starts.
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

## Exact Core Wasm proofs

`wasm-proof` proves the exact module bytes supplied to Wasmtime.
It reuses WasmCert's decoder, interpreter soundness theorem, and reduction semantics.
It does not prove Cranelift or Winch output.

```sh
python3 nix/setup-wasm-proof.py --out .tools/wasm-proof
./target/debug/compiler-lab validate wasm-proof \
  --proofs-root .tools/wasm-proof/tools \
  --case src/validation/wasm_proof/switch-sparse.json \
  --timeout-ms 600000 --min-free-mib 128 \
  --out runs/wasm-proof-switch
./target/debug/compiler-lab validate wasm-proof \
  --proofs-root .tools/wasm-proof/tools \
  --recheck runs/wasm-proof-switch \
  --timeout-ms 600000 --min-free-mib 128 \
  --out runs/wasm-proof-replay
```

Each accepted theorem covers all pairs of `i64` inputs.
Acceptance needs two fresh kernels and byte, specification, result, claim, axiom, instruction, SIMD, and incomplete-proof controls.
Replay uses retained module bytes without the emitter.

Buffers and contracts remain unsupported in this proof lane.
Ordinary Wasm execution supports buffers separately.
The upstream binary decoder remains trusted.
`--max-steps` bounds the upstream proof-producing interpreter and defaults to `256`.
An admitted case needs `--timeout-ms 600000` here, because each theorem takes 75 to 116 s.
The shared default is `30000`, which stops every admitted case, so name a longer timeout.
`--generation switch` generates one fixed switch shape from the seed. A sweep over seeds 0 through 23 admits two shapes: seed 21 (`word_wrap`) proves in 113 s, and seed 22 (no arms) proves too. The other 22 seeds report `unsupported` at once with the span rule.
A temporary `BI_br_table` and `BI_cvtop` guard let a dense module pass the feature guard.
The equality-chain replay still exceeded 40 seconds at bounds 12 through 24.
A concrete arm proves with `cbn` in about one second.
The symbolic default case still exceeded 240 seconds.
The default `cbn` stops at the dependent fuel match, so it needs `cbv`.
A shallow default variant also exceeded 360 seconds, so the six-block body is not the only cost.
A zero-offset variant also exceeded 600 seconds, so the opaque subtract is not the only cost.
The emitted branch table holds five targets.
Dense switches remain unsupported until the symbolic default replay is bounded.
`inventory.json` pins those 24 verdicts, and a test reads them back against the admission.
The switch profile keeps one step, so `--size` does not change its case.
A replay of the generated switch session passes in 116 s and keeps the same generator identity.
The profile also feeds the other lanes. Four generated switch cases, seeds 21 through 24, pass on the `clif` lane, and that set includes dense shapes.

The report lists its four logical axioms and five opaque SIMD parameters.
These parameters do not prove SIMD behavior.
The module guard rejects SIMD before proof admission.
Setup success alone is not a case theorem.

The scalar and branch cases in `src/validation/wasm_proof` admit their exact module theorem under two fresh Rocq 9.1.1 kernels on this host.
The scalar fixtures cover `add` with a zero immediate, `shr`, and `rotate_left` with nonzero immediates.
`scalar-max` uses the immediate `2^64 - 1`, and `empty` holds no steps. Both admit their theorem.
The retained branch fixtures cover all three conditions: `equal`, `unsigned_less`, and `signed_less`.
Two chain fixtures put a value-changing scalar step before and after a branch, so the selector is not the raw argument.
A switch whose label span is 256 or more lowers to an equality chain and admits its theorem. `switch-sparse` does this in 98 s, and `chain-scalar-switch` does it after a scalar step in 95 s.
`switch-boundary` adds labels at `2^63` and `2^64 - 1`, and `switch-offset` starts at label 97. Both admit their theorem.
`chain-switch-scalar` puts a `shr` step after the switch, so the model carries the switch result forward. It admits the theorem in 98 s.
`chain-scalar-switch-scalar` puts a `xor` step before the switch and a `shr` step after it. It admits the theorem in 111 s.
The threshold is exact. Labels `0` and `256` admit the theorem in 86 s, and labels `0` and `255` report `unsupported` at once.
A switch whose label span is below 256 lowers to a branch table. That shape reports `unsupported` with the span rule named, because the branch table costs more than 600 s here.
A scratch run with two dense arms and a relaxed guard also stops at 300 s, so the branch-table step sets the cost, not the arm count.
A case with one symbolic split closes inside 120 s. A case with two splits stops past 300 s here, so the admission refuses a case with two branch or switch steps.
A loop step reports `unsupported` with its own reason, because its replay grows past this budget.
A memory case reports `unsupported` with the admitted feature list.
A well-formed case that fails case validation also reports `unsupported`, and its report repeats the validation message, such as a repeated switch label. An absent case file stays an invalid argument with exit code 2, as in the other proof lanes.
Each report rejects its eight invalid controls: changed byte, changed specification, wrong result, changed claim, unexpected axiom, unsupported instruction, unsupported SIMD, and an incomplete proof.
The loop step does not close on this host yet.
Its parsed-module evaluation grows past 9.6 GiB of resident memory in ten minutes.
One interpreter step does not finish in 180 s, so a larger timeout does not help.
A fuel sweep does not help either. Fuel 8 fails in 13 s, and fuel 32 and fuel 64 both stop at 300 s.
The iteration count does not help either. A loop with limit 1 fails at fuel 8 and stops at 300 s at fuel 16.
A generated case always contains a loop step, so `--seed` and `--size` reports `unsupported` at once and keeps its case in the report.
The retained fixtures are the route that closes here.
`src/validation/wasm_proof/inventory.json` names every retained case and its verdict. A refused case also names its cause, such as a span or split rule. A test reads the file back against the admission function.
A larger `--max-storage-mib` moves the stop only, and the default reports `storage_limit`.
The residue lemma decides each value in turn, so the case count does not cause this growth.
An absent proof closure reports `unavailable`, and a buffer case reports `unsupported`.
A replay of the retained scalar bytes needs the same generator identity.

## Exact RISC-V artifacts

`riscv-proof` captures Cranelift RISC-V bytes without host execution.
`--max-steps` bounds generated-model steps for the artifact theorem and defaults to `4096`.
The default proof lane uses the current Sail-generated ArchSem V2 model, not the historical Basis model.
The [source pins](../src/validation/riscv_proof/pins.json) identify these revisions:

- Sail `0f51056900af85d0b18928d6ea2d2271d18184e8` (0.20.3).
- sail-riscv `a83603b6995428b9df2c464f98e18a7b0ae488fe`.
- lean-sail `1e5b216bf881ef08da160db63b44ecda430802d6`.
- Lean `98dc76e3c0a9b856c9b98726b713fb04fab16740` (4.29.0).

Nix generates 174 Lean source files and compiles the complete 134-module executable import closure.
The package retains the other 40 generated files without a compilation claim.
Kernel-only definitions avoid Lean's executable-code constructor-tag limit without changes to Sail instruction definitions.
The generated root module is `LeanRV64DExecutable`.
It imports upstream `handwritten_support/RiscvExtrasExecutable.lean` and the pinned lean-sail support.

The local proof bundle adds checked effect normalization, a bounded-fetch trace, and its soundness theorem.
It calls the generated `try_step`, decoder, execution functions, and ArchSem interpreter.
It does not substitute a local RISC-V instruction interpreter.

Trusted components include the generated definitions, handwritten support, fixed case specification, local proof support, both Lean kernels, Nix builders, and the execution environment.

```sh
python3 nix/setup-riscv-proof.py --state .tools/riscv-proof-current --offline
```

Use the recorded `setup.json` `root` with `--proofs-root`.
Setup builds proof support. It does not admit a captured case.
The obsolete `--basis` and `--executable` setup routes are not aliases.
Proof support resides in `src/validation/riscv_proof/current/`.
Nix recipes and builders reside in `nix/riscv-proof-current/`.

The closed scalar bundle targets the retained 52-byte, 13-instruction artifact at `0x80000000`.
Its universal theorem covers every input pair, ambient sequential state, stack pointer, and four-byte-aligned return address under the explicit entry-state constructor.
It proves the independent result in `a0` and return to `ra`.
It preserves SP, psABI callee-saved integer and floating-point registers, `fcsr`, and `vstart`.
All entry memory, tags, and Sail output remain unchanged.

Every read is an instruction fetch in `[0x80000000, 0x80000034)`.
No data reads or memory writes occur.
Exactly 13 instructions retire within the declared bound.
The real scalar artifact includes a constant-false BEQ and a final JALR.

General data-dependent branches and loops lack a proof.
Captures with any other length report `unsupported` with the retained length and the observed length.
Different captures, case specifications, addresses, and bounds must close their exact obligations.
Data buffers and attached contracts remain unsupported.
Unclosed statements and unsupported return shapes cannot pass.

Two fresh official and Nanoda replay pairs must accept the exact artifact statement and declaration closure.
Seven artifact controls and both kernel-invalid controls must reject.
The retained current-model admission and final-root controls passed with network operations denied.
The canonical Nix model's 134 compiled modules match the admitted model binaries byte-for-byte.
The [assessment](../src/validation/riscv_proof/assessment.json) records report paths, identities, and measured verdicts.
Each new artifact needs its own fresh acceptance report.

The checked CLI scalar admission and separate offline replay pass with the sealed proof package.
Each accepts two fresh official and Nanoda pairs and rejects all seven artifact controls.
Both kernels also reject the invalid Arena theorem.
`runs/issues-riscv-current-cli-evidence/summary.json` records reports and checker identities.
Branch and loop captures remain explicit non-proof results.
A RISC-V proof detail ends with one full stop.

`runs/issues-riscv-current-20261106` retains a fresh capture and admission set.
The scalar admission passes with two kernel pairs and twelve rejected controls, and its offline replay passes from the retained capture.
The branch capture of 68 bytes and the loop capture of 72 bytes report `unsupported`, not a proof.

Original Basis admissions remain historical records.
Their missing original generator revisions do not identify this separately generated current model.
The current lane assumes no equivalence to that older model and has no default Basis route.
The proof does not establish hardware behavior or universal compiler correctness.

## Independent Lean acceptance

Lean acceptance needs both the official fresh replay and Nanoda.
Each must also reject the retained invalid Arena theorem.
The export preserves the exact declaration roots and their transitive closure.
Only `propext`, `Classical.choice`, and `Quot.sound` pass the axiom policy.
The current per-invocation native evaluation axiom is refused.
An ordinary proof of the same proposition passes.
A transitive helper does not change the refusal.
The conformance corpus manifest records twelve cases across six categories.
The function eta, structure eta, binder, universe, proof-irrelevance, and inductive positives pass the official replay and Nanoda.
The renamed-declaration negatives fail the export closure.
A type mutation is rejected by the official replay and Nanoda.

Statement audits, repair, the Lean comparison lane, Aeneas, and RISC-V use this gate.
Any proof or control disagreement blocks acceptance.
Reports retain separate verdicts, executable identities, export hashes, elapsed time, and peak resident memory.
Missing profiles, tools, or evidence cannot count as acceptance.

`src/validation/lean_recheck/provision.py` builds separate profiles for the selected Lean versions.
The existing statement and repair toolchains remain unchanged.
The official checker and Nanoda remain distinct trusted implementations.
The exporter must preserve the selected declaration closure.

`--lean429` selects Lean 4.29.0 for the current Sail model.
Its exporter source revision is `caccfbebbc99077962b3321125b2375bb3fa22db`.
An exporter from another Lean version can reject compiled modules with `incompatible header`.

## MM0 certificate admission

### Purpose and setup

`mm0-certificate` admits one caller-frozen [MM0](https://github.com/digama0/mm0/tree/0d414c0bfdaaeb7fea571895127abc1fa5a3d956) certificate with the pinned parser-enabled `mm0-c` checker.
The first obligation family is a Noble wrapping-I64 constant-fold rewrite.
An accepted certificate is experimental model-level evidence.
It replaces no Lean check, because MM0 does not consume Lean exports.
The official replay and Nanoda requirements of [independent Lean acceptance](#independent-lean-acceptance) stay unchanged.

```sh
python3 nix/setup-mm0-certificate.py --out .tools/mm0-certificate
cargo build --locked
./target/debug/compiler-lab validate mm0-certificate \
  --tools-root .tools/mm0-certificate/tools \
  --request path/to/request.json \
  --out runs/mm0-certificate
./target/debug/compiler-lab validate mm0-certificate \
  --tools-root .tools/mm0-certificate/tools \
  --replay runs/mm0-certificate \
  --out runs/mm0-certificate-replay
```

Replace `path/to/request.json` with a caller-frozen request.
Supply exactly one of `--request` and `--replay`.
Replay reads the retained `submission/` copies and runs no proof producer.
The host needs `nix`, `nix-store`, and `nix-instantiate` on `PATH`.

[`nix/mm0-certificate.nix`](../nix/mm0-certificate.nix) builds the checker from the [pins](../src/validation/mm0_certificate/pins.json).
The pins name MM0 revision `0d414c0bfdaaeb7fea571895127abc1fa5a3d956`, its source NAR hash, its `git archive` digest, and each `mm0-c` source digest.
GCC 15.2.0 from nixpkgs `f205b5574fd0cb7da5b702a2da51507b7f4fdd1b` runs `cc -O2 main.c -o mm0-c` with Nix hardening disabled.
The closure retains the compiler wrapper command lines in `share/compiler-lab/build-checker.log`.
The pins prohibit `NO_PARSER`, `BARE`, and `HIGHWATER`.
Another build needs a separately qualified profile.
The closure also holds a negative `NO_PARSER` build for controls, GNU time 1.10 for measurements, and the pinned `peano.mm0` and `peano_hex.mm0` base theory.

Admission recomputes the canonical derivation with `nix-instantiate`, verifies the closure with `nix store verify --recursive`, and retains `nix path-info`.
The pins qualify binary digests for `x86_64-linux` only.
Another host reports `unsupported`.
An absent closure or Nix tool reports `unavailable`.

`--producer` also builds the untrusted `mm0-rs` producer without default features.
Fixture generation and [cost measurements](#measurements-and-recommendation) use it. Admission never runs it.

### Frozen request

The caller freezes the request before a producer runs.
Schema `1` has kind `compiler-lab-mm0-certificate-request` and two parts.

| Field | Content |
| --- | --- |
| `frozen.checker` | Profile `mm0-c-parser-v1`, build command, flags, defines, and `parser_enabled: true` |
| `frozen.obligation_profile` | `ngraph-i64-wrapping-v1` |
| `frozen.specification` | Caller theory digest, base theory imports in inclusion order, and flattened specification digest |
| `frozen.approved_axioms` | Full declaration of every axiom in the flattened specification |
| `frozen.definitions` | Full declaration of every caller definition |
| `frozen.interpretation` | Names of the modulus, wrapping addition, and wrapping multiplication definitions |
| `frozen.obligations` | Each required theorem declaration, its role, its subject, and an optional fold step |
| `frozen.subjects` | Subject names, representation, certificate format, and the digests of both graphs and the certificate |
| `presented` | Paths of the theory, flattened specification, MMB proof, subject files, and an optional producer receipt |

The request has a four-MiB byte limit, and the MMB proof has a 512-MiB byte limit.
Other presented files retain their declared size bounds.
Each read stops at its byte limit plus one, then rejects excess bytes before admission.
A file that grows after the metadata check cannot bypass the byte limit.
Complete input exactly at the limit remains eligible.

The reader checks regular-file type and size on the opened handle.
Unix opens use nonblocking mode, so FIFO input needs no writer for refusal.
Regular-file symbolic-link aliases remain supported.
These checks do not establish an atomic content snapshot or an OS security boundary.

Presented paths are relative to the request file.
A declaration matches by MM0 tokens. Each whitespace run in a math string counts as one space.
The roles are `endpoint-equivalence`, `fold-fact`, and `lemma`.
An endpoint obligation states equality of every ordered output for every input.
A fold fact states the wrapping sum of one certified step.
A lemma matches its frozen declaration only.
The producer receipt stays untrusted metadata, retained verbatim.
This abbreviated request shows one obligation of each role:

```json
{
  "schema": 1,
  "kind": "compiler-lab-mm0-certificate-request",
  "frozen": {
    "checker": {"profile": "mm0-c-parser-v1", "build": "cc -O2 main.c -o mm0-c",
      "flags": ["-O2"], "defines": [], "parser_enabled": true},
    "obligation_profile": "ngraph-i64-wrapping-v1",
    "specification": {"theory_sha256": "66dab1e3…", "imports": ["peano_hex.mm0", "peano.mm0"],
      "flattened_sha256": "87391df3…"},
    "approved_axioms": ["axiom ax_1 (a b: wff): $ a -> b -> a $;"],
    "definitions": ["def uadd (a b: nat): nat = $ (a + b) % modulus $;"],
    "interpretation": {"modulus": "modulus", "add": "uadd", "mul": "umul"},
    "obligations": [
      {"role": "endpoint-equivalence", "subject": "small", "declaration":
        "theorem endpoint_small (a: nat): $ 3 : 5 : umul a (uadd 3 5) : 0 = 3 : 5 : umul a 8 : 0 $;"},
      {"role": "fold-fact", "subject": "small", "declaration": "theorem ufold_small: $ uadd 3 5 = 8 $;"},
      {"role": "lemma", "declaration": "theorem fold_small: $ 3 + 5 = 8 $;"}
    ],
    "subjects": [{"name": "small", "representation": "ngraph-ir/0 ngraph-i64/0",
      "certificate_format": "ngraph-cert/0 ngraph-sem/0", "before_sha256": "3dd69fc4…",
      "after_sha256": "221caaec…", "certificate_sha256": "33117f98…"}]
  },
  "presented": {"theory": "theory.mm0", "specification": "retained/spec.mm0",
    "proof": "retained/proof.mmb", "generator": "retained/production.json",
    "subjects": {"small": {"before": "subjects/small/before.graph",
      "after": "subjects/small/after.graph", "certificate": "subjects/small/certificate.wire"}}}
}
```

A real request lists every approved axiom and caller definition, and full 64-digit digests.

### Admission stages

Every evaluation records each stage verdict.
The reported stage is the first refusal in this order, so a semantic refusal precedes a digest mismatch.

| Stage | Refusal cause |
| --- | --- |
| `request` | Empty inventory, no endpoint obligation, invalid digests, or unpinned imports |
| `checker-profile` | Changed build, flags, defines, profile, or a disabled parser |
| `checker-identity` | A noncanonical closure or a checker digest other than the qualified digest |
| `specification-parse` | Text outside the pinned MM0 statement grammar |
| `assumption-policy` | An unapproved, changed, missing, or arbitrary-proposition axiom, or an approved axiom outside the pinned base theory |
| `definitions` | A changed, missing, extra, or abstract caller definition |
| `interpretation` | A changed wrapping operation, a modulus other than 2^64, or a missing base theory anchor |
| `obligations` | A missing or changed required theorem, an extra caller theorem, or an axiom that states a required conclusion |
| `claim-reconstruction` | A stated claim that differs from the claim of the exact subject bytes |
| `theory-authentication` | A specification other than the flattened caller theory and pinned base theory |
| `specification-identity`, `subject-identity` | Bytes other than the frozen digests |
| `logical-check` | A checker rejection, with the checker stage |

The statement splitter also finds an axiom that shares a line with another statement.
The pinned base theory declares 16 `h2n` digit axioms that way, so the Noble fixture approves 49 axioms.

### Claim reconstruction

The subject decoder reads only the canonical `ngraph-ir/0 ngraph-i64/0` printer form.
It admits input slots and `input`, `const`, `i64.add`, and `i64.mul` nodes.
Another operation, a parameter slot, a shape, or a fact is `unsupported`.
The certificate decoder reads `ngraph-cert/0 ngraph-sem/0` envelopes with `FoldAddConstants` steps.
The adapter replays every fold on the original graph and requires the exact rewritten graph.

The representation relation reads I64 bits as a natural number below 2^64.
`i64.add` and `i64.mul` map to the frozen wrapping operations, and input slot `k` maps to theorem binder `k`.
All ordered outputs form one cons list that ends in `0`. Shared nodes unfold into repeated subterms.
An endpoint theorem needs one `nat` binder per slot, no hypothesis, and the original endpoint on the left.

The adapter parses each frozen theorem with the notations of the authenticated specification.
Its parser follows the pinned `mm0-c` precedence rules. It checks no sorts.
Closed numerals evaluate in the standard model: `d0`, `suc`, `add`, `mul`, and the `h2n` digit axioms.
An abstract definition, such as `mod`, is not a numeral.
The interpretation requires `def uadd (a b: nat): nat = $ (a + b) % modulus $;` and the matching multiplication, under the frozen names.

### Checker runs and outcomes

The checker runs as a bounded subprocess. Standard input holds the specification, and the argument names the proof.
The pinned limits are 1 GiB of address space, 20 s of CPU time, 16 MiB of file size, and no core file.
`--timeout-ms` bounds the wall time of each run and Nix command.

A Nix identity command that reaches a wall-time or storage limit keeps `timeout` or `storage-limit` at `checker-identity`.
Dependent checks without authenticated tools do not replace that cause with `unavailable`.
Independent refusals and unsupported cases retain precedence.
Reports preserve the native process record and command archive.

Checker verdicts need complete UTF-8 stdout and stderr captures.
Each pipe has a one-MiB bound. A complete capture at the bound remains eligible.
Truncated output and unknown or invalid UTF-8 report `tool-failure` before proof or invalid-control classification.
Timeout, storage, and signal outcomes retain precedence.

| Checker result | Classification |
| --- | --- |
| Exit `0` with no output | `accepted` |
| Exit `3` with `some theorems used sorry` | `rejected` at `sorry` |
| Exit `255` | `rejected` at the stage that names the pinned message |
| A capacity message, `SIGXCPU`, or a failed proof mapping | `resource-exhausted` |
| The wall-clock limit | `timeout` |
| Another signal, exit, or unexpected output | `tool-failure` |

The checker stages are `mmb-header`, `mmb-proof`, `specification-match`, `proof-or-specification`, and `unknown`.
Six pinned messages occur in both the proof verifier and the specification matcher, so they report `proof-or-specification`.

The admission outcomes are `accepted`, `refused`, `unsupported`, `unavailable`, `timeout`, `resource-exhausted`, `storage-limit`, `tool-failure`, `checker-disagreement`, and `invalid-control-failure`.
Only `accepted` exits `0`. Every other outcome exits `1`, and an invalid argument exits `2`.
Acceptance needs every stage, a fresh checker acceptance, and every required control.
Replay compares the fresh checker verdict with the retained verdict for identical bytes, and a difference reports `checker-disagreement`.

### Required controls

Each admission constructs 23 controls again. Each control names the stage and finding that must refuse it.
A refusal at another stage does not count.

| Control | Refusing stage |
| --- | --- |
| `mmb-sorry`: a proof stream with the Sorry opcode | `logical-check`, checker stage `sorry` |
| `arbitrary-axiom`: a valid derivation from `oracle_any (p: wff): $ p $` | `assumption-policy`. Raw checking accepts it |
| `arbitrary-axiom-named-sorry`: the same axiom named `sorry` | `assumption-policy`. Raw checking accepts it |
| `different-theorem`: a valid proof of another theorem and its own specification | `obligations`. Raw checking accepts it |
| `different-proof-frozen-specification` | `logical-check`, checker specification match |
| `extra-axiom`, `changed-axiom-formula` | `assumption-policy` |
| `renamed-axiom` | `assumption-policy`. Raw checking accepts it, because `mm0-c` matches no axiom names |
| `changed-definition` | `interpretation` |
| `missing-obligation` | `obligations` |
| `weaker-postcondition`, `stronger-precondition` | `claim-reconstruction` |
| `reordered-outputs`, `unrelated-endpoint`, `changed-shared-use`, `changed-consumed-bits` | `claim-reconstruction` |
| `stale-subject`: same meaning, changed subject identity | `subject-identity` |
| `truncated-proof`: cut inside the statement stream | `logical-check`, checker header or proof stage |
| `malformed-proof`: destroyed header | `logical-check`, checker stage `mmb-header` |
| `no-parser-checker` | `checker-identity`. The `NO_PARSER` build accepts the changed definition |
| `changed-checker-settings`: a `HIGHWATER` build request | `checker-profile` |
| `exhausted-address-space`: 16 MiB | `resource-exhausted` |
| `exhausted-wall-clock`: a specification stream that never ends | `timeout` |

The [control fixtures](../src/validation/mm0_certificate/controls/manifest.json) come from the pinned producer.
Controls derived from the submission need a submission whose proof checks.
A refused submission stays refused whatever these controls show.

### Reports

`report.json` has kind `compiler-lab-mm0-certificate-report`.
`admission` holds the outcome, the first refusing stage, the checker stage, and every refusing stage.
`logical_checking`, `exact_subject_admission`, and `correspondence` keep the logical check, the exact-subject claim, and the unproved representation separate.
`claim_descriptor` records the subjects, specification, propositions, quantifiers, representation relation, and abstract definitions.
`trust` classifies each boundary as checked, assumed, or unresolved. `authority` grants no Lean, deployment, or other family authority.
The run directory retains `submission/`, `binding.json`, `controls.json`, `closure-identity.json`, and each command record.
`binding.json` holds the digest of the compact frozen part, so the caller can compare it with its own record.

### Measurements and recommendation

The [assessment](../src/validation/mm0_certificate/assessment.json) measures the Noble issue 127 fixture, with ten runs of each step on a loaded 32-CPU host:

```sh
python3 nix/setup-mm0-certificate.py --producer --out .tools/mm0-measure
python3 nix/measure-mm0-certificate.py --setup .tools/mm0-measure \
  --fixture path/to/lane --retained-proof path/to/lane/retained/proof.mmb \
  --repeat 10 --out runs/mm0-measurement
```

| Step | Median wall time | Median peak RSS | Bytes |
| --- | --- | --- | --- |
| Flattening | 12 ms | 2.3 MiB | 34,499 specification bytes |
| Proof generation | 1,285 ms | 93.7 MiB | 1,242,656 proof bytes |
| Fresh check of the generated proof | 19.5 ms | 1.3 MiB | |
| Fresh check of the retained proof | 17.9 ms | 1.3 MiB | 1,242,704 proof bytes |
| Checker startup on a small fixture | 7.9 ms | 0.8 MiB | |

Generation is deterministic, and both proofs check against the same specification.
A complete admission with 23 controls takes about 18 s, mostly Nix closure authentication.
The recommendation is to continue this opt-in profile for bounded wrapping-I64 folds and stop expansion.
Expansion and promotion need a checked representation argument to the Noble Lean denotation and an independent second checker profile.
No speed advantage is assumed.

### Trust and limits

The fixture checks are not a soundness audit of `mm0-c`.
The pinned checker, GCC, glibc, the kernel, the Nix store, and the hardware remain trusted.
The adapter's decoder, parser, numeral evaluator, and graph-to-term projection are unproved code.
Cons injectivity, the `div` and `mod` characterization, and the `ngraph-sem/0` operation reading are assumptions in the report.
No checked representation argument connects this model to the Noble Lean denotation.
The MMB Sorry opcode fails in the checker. A declared arbitrary-proposition axiom fails in the assumption policy, under any name.
This profile has no second checker. `second_opinion` was not evaluated, and no profile asks for agreement of two checkers.

## Dafny verification pilot

The opt-in pilot verifies two authored programs with Dafny 4.11.0.
The array program proves a linear search's postcondition.
The graph program proves a bounded three-node reachability result.
The array driver runs the search on found, absent, and empty inputs.
The graph driver runs one three-node topology.
The expected outputs are `1, -1, -1` and `true true true`.
Two `{:test}` methods execute the same programs on concrete inputs.
Both trace tests pass.

```sh
nix shell nixpkgs#dafny -c sh -c \
  'python3 validation/dafny/run.py --dafny "$(command -v dafny)" --out validation/dafny'
```

The [receipt](../validation/dafny/receipt.json) records the tool identity, source hashes, verifier counts, raw output, execution, controls, and replay.
The controls cover a failing postcondition, `assume`, `{:verify false}`, a tautological postcondition, a false invariant, an off-by-one invariant, a bodyless axiom, an omitted frame, a skipped termination, a runtime test failure, a vacuity probe, a malformed tool output, and a missing tool.

The Dafny audit reports assumptions and `{:verify false}` attributes.
A declared vacuity probe checks each program's postcondition with an empty body.
The positive probes fail, so the postconditions are not vacuous.
A tautology probe verifies and is refused.
The probes are authored, not a general AST splitter.
The verifier records per-symbol progress and three elapsed samples.
The receipt records the sample range and stability.
The pilot also records the experimental total resource count and per-task counts.
Logical resource counts and physical elapsed time are separate measurements.
The graph fixture is a fixed three-node topology, not a general traversal.
The trace tests check concrete postconditions, not loop invariants at every step.
The complexity metric is experimental and does not identify every assertion batch.
This pilot tracks [#245](https://github.com/brittonr/compiler-lab/issues/245).
The default lanes stay unchanged.

## Switch lowering coverage

`Step::Switch` selects one exact label arm or the default. Saved cases allow at most 32 arms.
The fixed shape corpus in `src/switch.rs` follows the Xoranath GCC article and keeps its labels, stride, outlier, block, and bit-test shapes.
`cargo test --locked --test source_languages -- --ignored` runs the C family, Rust at O0 and O2, Swift, and Kotlin emitters over the whole corpus, and each emitted program agrees with `Case::expected()`. The C, Rust, Swift, and Kotlin switch runs pass on this host.
`cargo test --locked --lib` covers the CLIF execution modes and all three Wasm strategies over the same corpus.
The Kani harness `switch_selection` proves the exact-label and default rule under the suite bounds. A retained run named `issues-kani-switch-current-20261106` shows the whole harness set passing.
`runs/switch-guided-current-20261106` retains one generated case at seed 48 that covers 12014 new Cranelift region entries.
That coverage reaches both the `br_table` region of `cranelift-frontend-0.137.0/src/switch.rs` and the AArch64 `JTSequence` lines of `src/isa/aarch64/inst/emit.rs`.
The lane records which lowering a backend chose only through this coverage, not by disassembly.
The x64 `JmpTableSeq` code is not reached on this host.

## LLVM translation validation

`llvm-translation` compares real rustc and C probe IR at O0 and O2 through Alive2.
Each probe has one named external entry.
The report retains source, raw IR, prepared IR, tool identities, solver results, and native counterexample replay.
An absent `--case` file is an invalid argument with exit `2`. The message names the path.
A wrong case schema also names the path.
A translation lane detail ends with one full stop.

The [pinned setup](../nix/llvm-translation.nix) uses Alive2 v21.0, LLVM 21.1.8, and Rust 1.92.0.
Select its Rust toolchain explicitly.
Rust 1.99 needs separate LLVM 23 tools.

```sh
nix build --impure --expr '
  let
    f = builtins.getFlake (toString ./.);
    pkgs = import f.inputs.nixpkgs {
      overlays = [ (import f.inputs.rust-overlay) ];
    };
  in (import ./nix/llvm-translation.nix { inherit pkgs; }).tools
' --out-link .tools/llvm-translation
rustup toolchain link compiler-lab-llvm21 .tools/llvm-translation
./target/debug/compiler-lab validate llvm-translation \
  --toolchain compiler-lab-llvm21 \
  --clang .tools/llvm-translation/bin/clang \
  --alive-tv .tools/llvm-translation/bin/alive-tv \
  --case src/validation/llvm_translation/scalar.json \
  --timeout-ms 120000 --out runs/llvm-scalar
```

The input domain contains concrete `u64` pairs, without poison or undef inputs.
The Rust check adds `noundef` only to those entry parameters.
It expands Rust core helpers through LLVM `always-inline` and `mem2reg`.
These preparation passes remain trusted.
The C check compares its raw IR directly.
Neither check proves machine code or compiler correctness.

Alive2 classification needs complete stdout and stderr captures.
Each pipe retains at most one MiB.
An incomplete capture reports `unproved`, even when its retained prefix contains a success summary or counterexample.
A complete capture at the byte limit remains eligible.
Timeout and storage-limit outcomes retain precedence.

Both streams also need explicit UTF-8 evidence.
Invalid bytes or unknown encoding report `unproved` before proof or counterexample classification.
Genuine UTF-8 replacement characters remain eligible.

Alive2 text classification also needs a normal process exit.
An absent exit code reports `unproved`, even after a complete counterexample summary.
Normal zero and nonzero exits retain their existing classification rules.
Native timeout and storage outcomes retain precedence.

Use `--rust-alive-tv`, `--rust-clang`, and `--rust-opt` for a separate rustc LLVM version.
Use `--inject-masked-shift` for the deliberate fault control.
The control changes one actual O2 IR shift.
Acceptance needs native O0 agreement with the model and native O2 reproduction of the counterexample.

Only complete loop-free proofs receive universal acceptance.
Bounded loop results, timeouts, and counterexamples without native reproduction remain non-proofs.
Phase 2 lacks a released Trivet multi-block LLVM operational definition.
The inspected LLVM dialect cannot express branches, phi nodes, or back edges.
An existing theorem is not a prerequisite.
The [versioned Trivet source archive](https://arxiv.org/src/2609.19583v1) contains the paper, not the Lean implementation.
Its 21 files supply no executable control-flow definitions.
Each report retains this source evidence in `phase-two-evidence.json`.
This missing proof surface leaves issue 47 incomplete.

More source checks cover public LLVM model implementations, branches, and forks.
The Galois evaluator has branches and back edges, but its `partial def` functions supply no kernel reduction equations.
Its continuation interface also lacks laws for a monotone fixed point.
It omits needed instructions, poison rules, and simultaneous phi transfer for the captured LLVM domain.
These are source findings, not accepted loop proofs.

Equal interpreter errors do not establish refinement.
The retained evidence names the exact missing interfaces and captured LLVM operations.

A separate continuation probe preserves the Galois CPS bodies and replaces imported data types with parameters.
Lean 4.35 accepts four generic surface theorems and two standard arithmetic bounds with empty printed axiom lists.
The `partial_fixpoint` change fails its monotonicity check because `runSim` hides the recursive continuation.
This elaboration failure is not kernel rejection of an LLVM refinement theorem.
The probe does not define missing LLVM operations or prove loop refinement.

The public generic region relation supplies product payloads and recursive CFG structure.
The published scalar LLVM dialect cannot represent the captured C source's first `alloca i64`.
The scalar types also lack vector values. The operations omit captured intrinsics and the `samesign` promise.

The relation alone does not supply LLVM memory effects or branch-poison semantics.
The exact revisions and instruction locations remain in `phase-two-evidence.json`.
No LLVM instance, loop theorem, or new instruction semantics follows from this source review.

A later port uses the actual Galois AST, values, memory, monad, and evaluator.
It preserves historical truncation division and remainder instead of substituting modern Euclidean arithmetic.
Its scalar evaluator and selected memory and type helpers now expose kernel-visible definitions.
Both fresh kernels [accept eleven diagnostic theorems](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/llvm-actual-evaluator-port-20261104/source-admission.json) and reject the invalid control.
The export closure contains only the three permitted standard axioms.

The accepted counterexamples identify actual order-interface obstacles in the pointer helper and trace callback.
Other equations expose unsupported unsigned remainder and ignored overflow flags.
The port adds no poison semantics.
The recursive block and function equations and loop-refinement theorem remain unproved.
These diagnostics do not establish that every source-preserving port is impossible.

A separate [phi-transfer counterexample](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/llvm-actual-phi-transfer-20261104/report.json) uses the unchanged evaluator and valid LLVM IR.
Both kernels accept five conditional facts under the original eight-bit integer-lift equation.
The source runtime returns 22. LLVM returns 21 because its phi transfer is simultaneous.
The kernel type lift remains opaque. No loop-refinement claim follows.



### Public Vellvm model

[Vellvm](https://github.com/vellvm/vellvm/tree/9c27ecb78aaa31cbee12d421704878001786f38d) supplies public recursive LLVM execution definitions in Rocq.
The unchanged captured C loop executes for all three frozen inputs.
A [fresh Rocq check](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/vellvm-loop-20261105/result.json) accepts one recursive condition-block step and two phi equations.
The nonempty phi theorem uses a separate synthetic input. The captured O0 function has no phi nodes.
Wrong-result, wrong-block, and wrong-predecessor controls fail.

The semantic proofs retain four explicit public assumptions. This experiment adds no axiom or admitted proof.
The public full-module printer emits invalid metadata quotes. Exact function extraction succeeds without source repair.

A [later independent check](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/vellvm-public-evaluator-20261105/result.json) accepts three captured-function refinements between the public infinite-pointer and finite-pointer evaluators.
The proofs discharge every frozen argument-relation premise and retain six explicit public assumptions.
The relation can stop at source UB or finite-target OOM.
The public module-conversion equality and `burn` monotonicity also pass independent checks.
A changed finite input causes the unchanged theorem to fail.

The unchanged numeric claim remains unproved after separate 4 GiB and 8 GiB memory stops.
No optimizer refinement or numeric result follows from the evaluator-model relation.

An [earlier bounded reduction check](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/vellvm-public-evaluator-20261105-native-stage-b3d1/result.json) proves a 16-fuel `TauF` prefix.
Fresh Rocq compilation and independent checking accept that prefix.
The pinned Rocq build disables native computation.
Staged lazy reduction and two boolean-projection methods reach their separate memory stops below 2 GiB.

A retained run named `issues-llvm-tv-current-20261106` holds the phase-one evidence.
At `--smt-timeout-ms 120000` the registered scalar case reports `correct` with a universal domain for both the rustc and the C lane, and the report records the Alive2, Clang, rustc, and LLVM identities.
`runs/issues-llvm-tv-fault-current-20261106` shows that the injected masked-shift fault reports `incorrect` on both lanes, with a counterexample at inputs `[4, 0]` that reproduces natively: the reference and the O0 build return `562949953421312`, and the O2 build returns `0`.
`runs/issues-llvm-tv-loop-current-20261106` shows that a bounded loop reports `bounded_only` on the C lane and an unreproduced counterexample on the rustc lane, and that the run does not pass.
A small default timeout reports `timeout` and never `correct`.
Phase two remains unmet, because no kernel-visible Lean LLVM operational definition covers the captured loop class. Issue 47 therefore closes as not planned, with phase one recorded.
The exact numeric claim, optimizer refinement, and Lean acceptance remain unproved.

A [staged continuation](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/vellvm-public-evaluator-20261105-stages-b622/result.json) certifies twenty consumed Tau steps, with 19980 of the fixed 20000 observation fuel remaining.
The plugin-free independent Rocq check accepts that certificate.
The next single-Tau transition reaches the 1792 MiB sampled stop.

Parser output and extraction remain outside the kernel proof.
The existing Lean gate still needs a checked semantics bridge and an end-to-end theorem for the captured programs.
The CLI retains the `unavailable` loop outcome and identifies the missing bridge.
These results prove no loop refinement, termination, or retained artifact contract.
See the [verification record](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/continuation-verification-20261105D.json) for the exercised CLI results.

### Related work: inductive refinement types

[arXiv:2611.20867](https://arxiv.org/abs/2611.20867) presents CIRT, a calculus of inductive refinement types, by Ferrarini, Vazou, and Kavvos.
The paper gives a semantic model for subtyping, SMT-style equality, impredicative polymorphism, and stratified inductive types together, using a realizability model over partial equivalence relations.

The metatheory fits the Flux refinement-contract lane in #206 and the Creusot comparison in #241.
The lab's contract checks already pair a discharged obligation with a wrong-contract control, and that pairing is the anti-vacuity measure.
CIRT supplies no checker, so no obligation is derived from the paper.
This note is related work only, and it adds no lane.

### Related work: assembly-equivalent refinement and resource algebras

Two talk formulations inform the artifact-proof lanes in #129 and #130 and the process-semantics lane in #162.
The first formulates refinement theorems in Lean that connect a program's formal semantics to the executed assembly.
The second develops separating conjunctions over unital resource algebras for modular reasoning.
Both come from talks by Kiran, and the [talk announcement](https://x.com/Jack______M/status/2114494270623363101) and [follow-up post](https://x.com/kirancodes/status/2122526789918753113) are the public sources.
The claims are the speakers' own and unverified in this repository.
The lab's artifact proofs already bind a theorem to the current linked bytes, and the process semantics fixes the ELF behavior, so the two formulations point at the same boundary.
No LeanNYC development, resource-algebra library, or talk artifact is pinned.
This note is related work only, and it adds no lane.

### Related work: external dependencies in a Lean development

ZKLean proposes extending Lean verification across interconnected software with external packages and APIs.
The [project announcement](https://x.com/boredGenius/status/2114907638379221260) is the public source, and the claims are the authors' own and unverified here.

The relevant idea for the semantic dependency policy in #160 is representation, not trust.
Each external package becomes a named assumption with a pinned identity, a declared interface, and an owner, and the admission report lists every assumption beside the checked theorem.
An unresolved or unpinned dependency is a non-proof result, in the same way the Lean lane treats an unapproved axiom.
The lab's pinned-closure checks already record toolchain and library versions, and the dependency policy extends that recording to semantic assumptions.

No ZKLean development or artifact is pinned.
This note is related work only, and it adds no lane.

### Related work: failing proofs as bug localizers

V12 reports that failing x86 proof attempts on real C libraries localize implementation bugs.
The [announcement](https://x.com/v12sec/status/2123488956356644920) is the public source, and the findings are the authors' own and unverified here.

The finding complements the kernel-checked refutations in #161, the ELF observation relations in #166, and the proof-localized diagnostics in #248.
The lab's refutation control already turns a failed obligation into a checked negation with an identity-bound record, and the V12 report suggests reading a stuck obligation as a located defect instead.
A bounded check would seed one buggy x86 or ELF fixture, turn the stuck obligation into a structured counterexample diagnostic, and replay it independently.
No V12 artifact or checker is public, so no fixture or pin is added.
This note is related work only, and it adds no lane.

### Formal quantum computation

[arXiv:2611.09822v3](https://arxiv.org/abs/2611.09822v3) reports agent-synthesized quantum programs proved in Lean against frozen specifications, with the library under [google-deepmind/formal-quantum-computation](https://github.com/google-deepmind/formal-quantum-computation).
The lab records the paper and the pinned library at `489edc7`, which pins Lean v4.35.0, Mathlib `56a0058`, and Physlib `af04d60`.

A bounded attempt ran `lake exe cache get` in a fresh work directory and stopped there.
The host held 5.6 GB free, and the mathlib cache exceeded that space, so the decompression failed with `No space left on device`.
The library build did not start. The [receipt](../validation/formal_quantum/receipt.json) keeps the pin, the manifest entries, the command, and the failure.

The result is paperwork plus a host limit.
It is not a proof admission, not a semantic-dependency comparison under #160, and not a Physlib result under #274.
The toolchains stay separate: #274 pins Lean v4.36.0, and this repository pins v4.35.0.
A retry waits for a host with more free disk.
The `QuantumComputationSpecs` library allows `sorry` and is not a proof target.
No comparator run is in scope.

### Creusot contract lane status

The opt-in lane would compare Creusot mutable-borrow contracts with the existing Rust verification approaches.
The Creusot workspace at `a81df7816` (0.16.0-dev) builds `cargo-creusot` and `creusot-rustc` with `nightly-2026-10-26` and `rustc-dev`.

The proof run needs an opam switch with OCaml 5.3.0, the why3 coma fork at `05bf4ddf`, `why3-ide`, and `why3find` at `89dd8721`.
`./INSTALL --external z3` stopped at `conf-autoconf` and then needs the GTK conf packages.
The upstream why3 1.8.2 cannot read Creusot's `.coma` output, so the fork is part of the closure.
The host held 3.7 GB free.

No contract is verified, and the [receipt](../validation/creusot/receipt.json) records the gate.
The lane starts when the pinned opam closure builds or a prebuilt Creusot stack is available.

### TLA-Verus temporal proofs

The opt-in lane verifies a pinned Verus embedding of TLA temporal logic.

```sh
python3 validation/verus_tla/run.py \
  --checkout .tools/verus-tla --verus .tools/verus
```

The checkout is `anvil-verifier/verus-tla` at `3390e18`. The Verus release is `0.2026.11.02.8bf68ee`, which matches the pinned `vstd` revision.

| Target | Verified | Errors |
| --- | --- | --- |
| Library: defs, rules, state machine | 141 | 0 |
| `mutex_example` | 143 | 0 |
| `repair_example` | 143 | 0 |
| `cache_example` | 146 | 3 |

The counts include the library that each target depends on.
The cache example reports three errors on this Verus build, and the receipt records it as a finding.

The control inserts `assert(false)` into the first library proof body. The run reports one error, so a broken proof cannot pass.

The lane also holds a lab-authored spec for the cache protocol in `src/cache_protocol_example.rs`, added to the tool checkout.
It keeps the publication and reuse state, the four safety properties, and the report gate from `src/validation/cache_protocol/model.rs`.
Four per-action preservation lemmas discharge the invariants: successful reports require matching inputs, a matching artifact, the current epoch, and a passing verified build or a cache reuse.
The target reports zero errors, and the lane pass condition includes it.

The real chain is proved: under weak fairness of the three phase transitions, the protocol reaches the reported phase from the initial state.
Each step uses `wf1` against the same transition relation, and `leads_to_trans_n` composes start to bound, bound to published, and published to reported.
The fairness assumptions are explicit inputs, so an unfair schedule proves nothing.
The Stateright model in `src/validation/cache_protocol` checks a declared request count.
The Verus chain is unbounded over the phase sequence, so it covers every request count for the modeled transitions.
The safety invariants are unbounded over the state space in the same way.
A separate phase-only skeleton keeps the repair-example shape for the rule chain.

Verus, the bundled SMT solver, and `vstd` remain trusted.
The examples prove the temporal-logic machinery and two small protocols, not the lab's cache and repair protocol.
That instantiation stays open.

### Effect independence lane

The `validation/effect_independence/run.py` lane runs one bounded independent-effect graph.
Each of the three schedules reaches the frozen final regions `{A: 2, B: 3}` and matches the expected frame.
The `write_a_before_read` control uses the stale read and reaches `A = 1`, so the dependent reorder is detected.
The [receipt](../validation/effect_independence/receipt.json) records the orders, finals, and hashes.
The profile is a scalar pilot: it does not prove footprint soundness or admit arbitrary graph rewrites.

### Lean tactic lane

The opt-in lane checks a small core-library obligation manifest with Lean 4.33.1.
The `omega` tactic closes the three arithmetic obligations, `simp` closes `zero_add`, and `grind` closes `add_comm_grind`.
The manifest hash and the toolchain commit stay in `validation/lean_tactics/receipt.json`.
No Mathlib, Aesop, or Duper bundle is pinned, and no retrieval or external-agent arm ran.
The receipt is partial.

### Lean proof reuse

The opt-in lane replays retained Lean exports through the fresh kernel checks.

```sh
python3 validation/lean_reuse/run.py
```

The lane uses the two application obligations, `application-saturating-counter-positive` and `application-slice-range-positive`.
Each retained export is hashed, and the export and Nanoda run again on the retained closure.
Both accepted in under a second per case in the recorded run.

| Case | Official export | Nanoda | Cold compile | Cold export |
| --- | --- | --- | --- | --- |
| `application-saturating-counter-positive` | 0.505 s | 0.198 s | 0.352 s | 0.048 s |
| `application-slice-range-positive` | 0.487 s | 0.191 s | 0.336 s | 0.048 s |

The cold leg rebuilds the module and re-exports it.
For these small modules, the two fresh checks cost more than the cold elaboration, so the reuse saves the compile and export but not the dominant cost.
Larger modules, where elaboration dominates, are the reuse case; the lane measures the shape only.

`--expect <receipt>` compares the export digest with a previous receipt.
A changed export reports `stale-export` and is not checked.
A cached verdict is never admitted: both checkers run on every accepted export.

The cache key is the whole retained export closure plus the profile, exporter, and checker identities, which is the conservative form.
Selective invalidation is not claimed.
The cold leg now measures the compile and export cost for the same two modules.

## Sources

- [Kani](https://model-checking.github.io/kani/): bounded Rust verification through CBMC.
- [MM0](https://github.com/digama0/mm0/tree/0d414c0bfdaaeb7fea571895127abc1fa5a3d956): the specification language, the [MMB format](https://github.com/digama0/mm0/blob/0d414c0bfdaaeb7fea571895127abc1fa5a3d956/mm0-c/mmb.md), and the `mm0-c` checker.
- [OSS Verify proofs](https://github.com/theorem-labs/oss-verify-proofs): exact statements, controls, and trust assumptions.
- [Linux Process Semantics](https://github.com/theorem-labs/rocq-linux-process-semantics): the reused RISC-V process model.
- [Formal verification article](https://www.anthropic.com/research/formal-verification): fixed claims, external generation, independent checks, and library reuse.
- [Miri](https://github.com/rust-lang/miri): execution checks under an explicit memory model.
- [Stateright](https://github.com/stateright/stateright): finite-state checks and acyclic eventual-return properties.

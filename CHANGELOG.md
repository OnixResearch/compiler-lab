# Changelog

## Unreleased

- Freeze an operation mask for `generate`, `run`, and `guided`. Reject an empty, duplicate, unknown, or partial selection before the first trial.
- Record the mask and trial identity in campaign and guided reports and decisions. Add `operation-mask.json` to each retained bundle.
- Reject a changed mask, changed case bytes, or a binding from another mask during replay and reduction. Keep the original mask in reduced evidence.
- Decode old configurations and bundles without a mask field.
- Check the selected release executable against Cargo metadata. Reject stale package versions.
- Pin the lane package outputs for the current Nix system. Reject missing or extra manifest entries and check the LLVM `dev` output at its actual link.
- Run the four pinned lanes with the executable from the Cargo build report. Support a separate target directory and macOS Bash 3.2.
- Build both lane runner paths from recorded package outputs. Pin the Rocq and OCaml library paths instead of scanning extra checkout directories.
- Run boundary tests from the runner's checkout. Reject an empty test run and preserve the Cargo exit status on failure.
- Check all three direct Cargo corpus tests. Reject empty, filtered, or incomplete Mantle workspace test results.
- Preserve source fixtures in nested `target` directories. Exclude tagged Cargo caches and root Nix result links from build-system snapshots.
- Report the native status and command record for a direct Cargo reference failure. Retain the revision, exit code, and diagnostic.
- Use the same build stage for the outcome and diagnostic. Keep the first failure of equal priority across stages and adapters.
- Check both the process timeout and script entry for the direct Cargo timeout control. Record the control match before the next build.
- Keep the failed validation outcome and detail in `before_storage_check` when the final storage check also fails.
- Use the final pass result for the CLI verdict when a validation report has no outcome label.
- Accept storage diagnostics in the statement-audit result schema. Reject a pass with a storage error.
- Use one final storage measurement for the validation verdict and `storage.json`. Keep the used and free byte counts consistent.
- Reject a statement audit if its proof directions report different sets of imported modules. Ignore list order.
- Add the kernel receipt hash to statement-audit case evidence. Check the receipt and case evidence hashes in the pilot.
- Preserve producer replay timeouts and storage stops. Do not count an incomplete kernel recheck as a statement-audit proof refusal.
- Accept a Lean checker success record from Nanoda or official export replay only if its declaration count is a positive decimal integer.
- Check the full producer replay line for the requested Lean module. A record for another module cannot establish proof acceptance or rejection.
- Report `harness_error` if a statement-audit proof direction omits a direct import from the frozen manifest.
- Preserve a SemantEq proof-audit `ERROR` as `harness_error`, even if the auditor did not select theorem roles. Do not count it as a negative control.
- Reject `--case` and `--proofs` on a statement-audit repair corpus run. A mixed selection cannot satisfy a corpus control.
- Check the supplied statement-audit fixture hash before SemantEq setup. A stale submission reports `harness_error` even without the optional tools.
- Reject an empty or whitespace-only supplied proof before SemantEq runs. Report the file and proof direction instead of a successful negative control.
- Check the native statement-audit report against the requested mode. Each direction with a verdict must report its exact requested proof term.
- Stop the native statement audit on evidence I/O errors. A fixture write failure cannot count as a proof refusal.
- Check completed statement-audit search verdicts against both direction results. Missing or contradictory search evidence cannot satisfy a negative control.
- Bind each statement-audit search record to its selected proof and direction. Missing, extra, or substituted proof records give `harness_error`.
- Check each statement-audit verdict against the exact path and contents of its proof fixture. A verdict for another case cannot satisfy a negative control.
- Check the retained proof file for each native statement-audit refusal. A missing or different file gives `harness_error` and cannot satisfy a negative control.
- Check statement-audit verdicts against their diagnostics. Include the proof direction and first failure reason in the case report for a `FAIL` without a separate native refusal.
- Check for matching integer returns before Wasm adapter fault reduction or replay.
- Add a numeric Wasm corpus and report fuel exhaustion apart from agreement.
- Check runtime Wasm `f32.add` result bits against SoftFloat 3e and replay the comparison.
- Check each ABI Cafe function result before accepting the call direction or summary.
- Check four- and five-field `f32` records across the Darwin arm64 C ABI in both call directions.
- Protect the LLVM pipeline replay reference before work cleanup. Report a missing held-out case as a mismatch.
- Measure x86-64 LLVM function bytes separately from file and section sizes for both pipeline fixtures.
- Check native vector loops against the scalar model at every prefix length. Bind vector coverage to the exact loop remark.
- Measure omitted writes in bounded-buffer cases. Distinguish detected writes, overwritten writes, and other undetected writes.
- Report exact teacher byte matches across dataset splits without changing split membership. Distinguish absent matches from incomplete evidence.
- Check one shared Java class in three HotSpot modes. Report C2 installation and later runtime events separately from model agreement.
- Check optimized LLDB stops against exact fixture markers before local values. Distinguish unavailable locals from incorrect readable values.
- Count a campaign case as failed if any backend fails. Keep unresolved cases separate and identify the failed backend in the case report.
- Append each campaign case once. Publish a progress checkpoint after each case and one complete `campaign.json` at the end.
- Reduce retained Verilog witnesses by input only. Replay the original reference program and exact module on the reduced inputs.
- Accept the Noble wrong-fold control only if Alive2 refutes the LLVM pair. A missing report or a concrete disagreement alone cannot satisfy the control.
- Check external driver paths and BLAKE3 digests before a benchmark comparison. Use `--allow-cross-compiler` to compare different known drivers.
- Select the exported `.#compiler-lab` package in the Linux and macOS CI package check.
- Run documentation subprocess checks against the CLI that Cargo builds for the selected target directory. Use the project shell for the Rocq and F* checks.
- Bind diagnostic suggestions to the source digest and check a rustc `E0384` edit.
- Accept expected compiler errors and check recovery across a module rename.
- Compare Rust constant and runtime switch results with the case model at O0 and O3.

## 0.1.1
- Rewrite a schema-1 Case with egglog.
- Reduce a schema-1 Case with egglog.
- Check the Noble constant fold with egglog.
- Run the package library tests with their declared check tools.
- Record the Bazel prefetch home-config requirement.
- Summarize the blocked validation gates.
- Accept the dated Buck2 release version.
- Build the Reindeer bootstrap with the declared C and C++ drivers.
- Skip the optimization pilot on a host without its x86_64 target.
- Check the egglog extracted terms with the LLVM pair lane.
- Use the debug binary in the egglog candidate pilot.
- Avoid the `ps` time column that needs an entitlement in the runtime check.
- Name the coverage and guided test filters in the guide.
- Name the adapter and wasm2c commands in the guide.
- Find a working C compiler for the chicken control.
- Pin the F* and Rocq OCaml closures for the lane tests.
- Read the Rocq zarith path from the lane tools.
- Record Charon stage failures in the translation pipeline.
- Retain the failed Charon source in the stage failure.
- Replay retained pipeline stage failures.
- Reduce retained Charon stage failures by regenerated case size.
- Record C execution disagreements in the translation pipeline.
- Reduce retained C execution disagreements to the failing input.
- Record per-case source, LLBC, and C provenance in the pipeline.
- Record per-case Rust and compiled C artifacts in the pipeline.
- Build a static C library and consumer in the pipeline.
- Write a per-case pipeline bundle.
- Replay retained pipeline bundles.
- Reject a changed artifact in the bundle replay.
- Reject a swapped case in the bundle replay.
- Declare and check the bundle entry and ABI.
- Retain and check the glue support input in the bundle.
- Test a stale successful pipeline bundle report.
- Reject a missing bundle artifact.
- Retain and check per-case pipeline commands.
- Record the bundle seed, steps, and input vectors.
- Pin and build wasm2c for the Wasm translation lane.
- Add a scalar wasm2c conformance lane.
- Test a deliberately wrong wasm2c C route.
- Replay the exact retained wasm2c translation.
- Report wasm2c translation and availability failures.
- Add a bounded-buffer memory wasm2c profile.
- Run the bounded-buffer memory through spacewasm.
- Pin three open-toolchain FPGA fixtures.
- Run the eBPF interpreter and JIT differential.
- Record the eBPF diagnostic repair gate.
- Run the iCE40 decode path.
- Run the LLVM execution and reduction controls.
- Record the Creusot contract gate.
- Record the LEAF runtime gate.
- Record the Cryptol contract gate.
- Record the TT-MLIR P150 gate.
- Record the TT-Lang P150 gate.
- Record the OpenShell containment gate.
- Record the CUDA frontend gate.
- Record the Noble graph gate.
- Run the Lean tactic obligations.
- Record the MLIRBench fixture gate.
- Run the effect independence schedules.
- Record the GPU spatial pipeline gate.
- Record the Fidget JIT gate.
- Record the Fidget differential gate.
- Record the RAPx proposal gate.
- Record the a-mir-formality gate.
- Record the Flux refinement gate.
- Add the borrow, move, and drop extractor.
- Hook the borrowck query and export the borrow set.
- Export move paths and drop terminators.
- Export write places and call targets.
- Compute the may-write summaries.
- Record the effect normal-form gate.
- Record the effect extraction gate.
- Record the sample-PGO gate.
- Record the Relax adapter gate.
- Record the Relax live session gate.
- Record the protocol correspondence gate.
- Record the Fil-C gate.
- Record the IVM benchmark gate.
- Record the lambda sharing gate.
- Record the interaction-net gate.
- Record the Vine-to-Ivy gate.
- Record the runtime fuzz harness gate.
- Record the binary ELF pair gate.
- Record the binary proof claims gate.
- Record the Lean project admission gate.
- Record the counterexample corpus gate.
- Record the AArch64 ELF process gate.
- Record the IVM parallel error gate.
- Record the Vine effect algebra gate.
- Record the Serc bytecode gate.
- Record the Owi integration gate.
- Record the Owi facts gate.
- Record the Owi campaign gate.
- Record the stack milestone gate.
- Record the bit-vector certificate gate.
- Record the proof milestone gate.
- Record the modular proof gate.
- Record the inverse dataset gate.
- Record the AArch64 ELF import gate.
- Record the binary reconstruction gate.
- Record the array contract gate.
- Record the Futhark gate.
- Record the target runner gate.
- Record the proof consumer gate.
- Record the release infrastructure gate.
- Record the DiffusionGemma gate.
- Test a trap module on the wasm2c and Wasm routes.
- Test separate wasm2c instance lifetimes.
- Test a table indirect call on the wasm2c and Wasm routes.
- Test an imported host function on the wasm2c C and Wasm routes.
- Retain tool-supplied LLBC span mappings.
- Retain generated C line mappings in the pipeline provenance.
- Detect stale pipeline span mappings.
- Classify merged and ambiguous pipeline mappings.
- Categorize Charon failures and reject extractor rejections as crash targets.
- Categorize C compile failures and guard the wrong-result reducer.
- Test the pipeline C compile timeout category.
- Run the pinned Lean minimizer on a guarded fixture.
- Test an erased Lean guard in the minimize profile.
- Check the pinned Lean toolchain and test a substituted toolchain.
- Test a changed Lean expected message.
- Retain the Lean minimizer progress log.
- Add proof-preserving and diagnostic-only Lean minimization scopes.
- Test a failed Lean final replay.
- Reject an injected Lean sorry in the proof-preserving mode.
- Reject an unrelated Lean failure in the final guard.
- Reject a missing Lean import in the reduced source.
- Retain the Lean guard policy and Lake configuration.
- Check the Lean guard after each minimizer pass.
- Record Lean project source and import provenance.
- Test a Lean minimizer timeout.
- Enforce and test the Lean profile storage budget.
- Check the Lean guard after each accepted candidate.
- Record the Lean local-module import limitation.
- Pin and build the Lean diagnostic minimizer.
- Add localization and reproduction attribution to pipeline reports.
- Test a stale Charon executable in the pipeline recheck.
- Stop the pipeline on a Rust reference disagreement.
- Retain LLBC error messages and test unsupported Charon input.
- Test the pipeline C resource-exhaustion category.
- Restore the missing capability profiles.
- Advertise the pipeline recheck and reduce modes.
- Recheck reduced Charon stage failures.
- Record the zero-offset dense-default replay result.
- Record the shallow dense-default replay result.
- Size the dense switch target table to its span.
- Record the dense-switch feature-guard and symbolic-default cost findings.
- Port SemantEq to Lean 4.33 and record the build.
- Add a pinned Lean REPL session adapter.
- Add a native-artifact consumer with recheck and report acceptance.
- Add a bounded cold Lean session adapter.
- Add a SystemVerilog ast-grep proposal and fixture controls to RTL admission.
- Measure a line-pinned Lean model against the scalar interpreter.
- Record a live ast-grep mutation pilot beside the syn provider.
- Add a source-feature inventory and one structural corpus edit.
- Add ast-grep expression proposals to Rust ICE reduction.
- Extend external consumers to verus-artifact, repair-submit, and repair run/recheck reports.
- Bind the repair run consumer to the claim contract and postcondition identities.
- Require a clean repair summary with no unknown, unsupported, or rejected rows.
- Add a regression test for absolute Cargo source paths in the corpus.
- Add pinned cfg-if 1.0.5, equivalent 1.0.3, colorchoice 1.0.5, form_urlencoded 1.2.2, stable_deref_trait 1.2.1, number_prefix 0.4.0, typeid 1.0.3, crunchy 0.2.4, tree-sitter-language 0.1.9, and rustc-hash 1.1.0 corpus snapshots.
- Record the Bazel build-system pass.
- Add a Lean library identity check and build command.
- Record the CIRCT HW/Comb export gate for the signed-scale pilot.
- Add a live ast-grep mutation provider to source-fuzz.
- Run a fresh Verus artifact recheck when the submission requests it.
- Consume a retained Verus artifact proof in repair submissions.
- Reject artifact claims in repair submissions.
- Retain the ast-grep proposal compilation pilot.
- Add opt-in shift and comparison mutations to source-fuzz.
- Add a policy-call budget and exhaustion fallback to the live adapter.
- Add compiler-failure controls for every guided policy.
- Record the Soteria retain-current decision and its measured cost.
- Add a live policy adapter and retained replay to the guided lane.
- Freeze the Soteria harness files by a combined digest.
- Check the frozen Soteria bounds and record the Soteria binary digest.
- Add named-law coverage and unsupported, exhausted, and partial outcomes to the Soteria lane.
- Retain the exact repair-semantics policy bytes with each implementation submission.
- Bind implementation repair submissions to the declared repair-semantics policy digest.
- Require the semantic gate on run and recheck implementation repairs.
- Require a fresh repair-semantics report for implementation repair submissions.
- Route production repair admission through a typed core and check its finite refinement against the protocol model.
- Add a default-off Wasm fuzz and shrink lane.
- Add the wasmi interpreter and minimized replay to the Wasm fuzz lane.
- Add the invalid-module and unsupported-feature controls to the Wasm fuzz lane.
- Add the pinned Wasm tool setup script under .tools.
- Add the pinned x4c P4-to-Rust pilot lane with an authored oracle.
- Add the table operation and unknown error cases to the x4c pilot.
- Add the broadcast output and the ether type endianness to the x4c pilot.
- Add the slice assignment to the x4c pilot fixture.
- Add the SoftNPU table-state management cases to the x4c pilot.
- Add the payload preservation check to the x4c pilot.
- Add the pinned egglog scalar-candidate experiment with pair checking.
- Add the held-out measurement to the egglog experiment.
- Add the borrow-checker revision comparison pilot.
- Record the revision flags and add the truncated-output parse tests.
- Add the solver comparison replay and missing-flag control.
- Add the native-tool adapter conformance check.
- Add the compiletest bundle replay.
- Add the external candidate intake to the source fuzz lane.
- Add the unicode and span controls to the external candidate intake.
- Bound the parsed bracket nesting in the external candidate intake.
- Record the crash and timeout outcomes for the external candidate intake.
- Replay a crash trial bundle from the external candidate intake.
- Add the stale-envelope and extra-field controls to the external candidate intake.
- Declare the candidate and compile budget in the external manifest.
- Refuse every entry of a conflicting duplicate identity.
- Convert ast-grep proposals to external candidate manifests.
- Record the 16-seed external pilot with a null result.
- Run the built-in pilot arm at three sampling seeds.
- Reduce a compiler-signal contract from the external candidate intake.
- Run the frozen final half of the external pilot.
- Add the pinned VeriISLE rule-check runner and its controls.
- Replay the VeriISLE counterexamples against the mutated rule.
- Log the concurrent correctness witness paper as related work.
- Log the CIRT refinement-type paper as related work.
- Log the LeanNYC refinement and resource-algebra talks as related work.
- Log ZKLean and the external-dependency policy idea as related work.
- Log the Harmonic C-to-Rust equivalence workflow as related work.
- Log the V12 failing-proof localization findings as related work.
- Attempt the pinned formal-quantum library build and record the disk limit.
- Record the Creusot tool-chain gate for the contract lane.
- Add the application obligation catalog and its checker.
- Prove the saturating-counter obligation through the Lean corpus.
- Prove the slice-range obligation through the Lean corpus.
- Prove the packed-fields obligation through the Lean corpus.
- Add the five fault controls to the determinism lane.
- Prove the signed-scale obligation through the Lean corpus.
- Prove the mix64 obligation through the Lean corpus.
- Add the Boolean interaction fabric pilot.
- Add the reset isolation and eight fabric controls.
- Add the fabric commit-sequence cover and revision record.
- Add the pinned TLA-Verus temporal proof lane.
- Add the lab cache-protocol spec to the TLA-Verus lane.
- Prove the cache-protocol safety invariants in the TLA-Verus lane.
- Add the cache-protocol liveness skeleton.
- Prove the cache-protocol liveness chain under three fairness assumptions.
- State the unbounded cache-protocol result beside the bounded Stateright model.
- Add the retained Lean export replay lane.
- Measure the cold compile and export cost beside the warm checks.
- Add the frozen Boolean circuit profile with C and RTL checks.
- Add the bit-packed batch path to the Boolean circuit lane.
- Retain the circuit fixture, schema, runner, and tool identities.
- Add the rustc_public MIR extraction lane.
- Pin the extractor build identity and refuse a stale one.
- Compare the extractor inventory with Charon on the fixture.
- Record the compiler flags and dependency names in the extractor record.
- Record the MIR phase in the extractor record.
- Record the monomorphized instances beside the definition items.
- Check the opaque callee and the record-field staleness.
- Refuse a truncated or oversized extractor record.
- Add the Rustlantis custom-MIR seed lane.
- Replay the recorded Rustlantis disagreements from their seeds.
- Try the whole-function reduction on the Rustlantis disagreements.
- Add the Rustlantis classifier controls.
- Sweep a 40-seed Rustlantis corpus with feature markers.
- Run the Rustlantis deliberate-control fixtures.
- Correct the Rustlantis feature markers and confirm the corpus coverage.
- Add the statement-level Rustlantis reduction.
- Add the Rustlantis bisection fixture.
- Add the deliberate Rustlantis observation-difference fixture.
- Add the Boolean circuit packing-boundary check.
- Add the recent-results belt RTL lane.
- Recheck the scalar contract composition for the obligation catalog.
- Add a default-off Isabelle session lane for one integer module.
- Add an opt-in x4c shift cohort with a model mutant control.
- Add an opt-in Soteria lane for the pinned iddqd laws.
- Add an opt-in egglog expression pilot with a wrong-rule control.
- Add a repair-semantics profile with a finite codec domain and six controls.
- Add a generator-neutral repair submission action.
- Add the capacity-4 belt variant and four more controls.
- Add the Boolean circuit emission controls.
- Complete the Boolean circuit emission control set.
- Separate the Boolean circuit node, operation, and cell counts.
- Add the query, profile, and instrumentation bindings to the adapter check.
- Add the pinned Alive2 checking to the LLVM pair lane.
- Add the compiletest suite profiles with a failing control per family.
- Extend the compiletest pilot to two MIR and two codegen fixtures.
- Widen the Wasm fuzz corpus to twelve seeds and both exports.
- Add the Wasm fuel exhaustion control.
- Record Wasm branch coverage.
- Add a Wasm branch and internal-call fixture.
- Refuse native evaluation axioms in the Lean recheck lane.
- Add a Lean conformance corpus manifest with eta cases.
- Add a semantic Lean export mutation that both checkers reject.
- Add the binder substitution category to the Lean corpus.
- Add the universe level category to the Lean corpus.
- Add the proof irrelevance category to the Lean corpus.
- Add the inductive declaration category to the Lean corpus.
- Add a default-off LLVM pipeline pair lane.
- Add a replay mode to the LLVM pipeline lane.
- Add object sizes, pipeline times, and the runtime limit to the LLVM pipeline lane.
- Add the held-out multiplication evaluation to the LLVM pipeline lane.
- Add the arm64 native runtime to the LLVM pipeline lane.
- Add a default-off pinned xDSL SMT pair and PDL lane.
- Add wrong-width and narrow-PDL skip controls to the xDSL SMT lane.
- Add omitted, unsupported, and concrete-witness controls to the xDSL SMT lane.
- Add a replay mode to the xDSL SMT lane.
- Add the xDSL attribute policy, full outputs, and trust report.
- Add a default-off pinned Dylint diagnostic and proposal pilot.
- Extend the Dylint pilot with Unicode, multi-part, replay, and storage controls.
- Add the source-fuzz gate and crash control to the Dylint pilot.
- Add a default-off Cargo 1.100 shared build-directory scenario.
- Add a default-off pinned ABI Cafe C ABI profile check.
- Add a value-mismatch fixture and replay to the ABI Cafe lane.
- Add a reordered-response control to the rust-analyzer pilot.
- Add overlap and truncated-response rust-analyzer controls.
- Add a cancellation control to the rust-analyzer pilot.
- Add a proc-macro control to the rust-analyzer pilot.
- Record the rust-analyzer build-script incomplete outcome.
- Add an unresolved-import rust-analyzer control.
- Add the default-off rust-analyzer proposal pilot.
- Record references, rename edits, collision, and stale-snapshot controls.
- Add a skipped-termination Dafny control.
- Add a runtime failure control to the Dafny pilot.
- Add bodyless and omitted-frame Dafny controls.
- Record Dafny logical resource counts.
- Add Dafny trace tests for concrete inputs.
- Add verifier-backed vacuity probes to the Dafny pilot.
- Repeat Dafny verification and record elapsed samples.
- Add false-invariant and off-by-one Dafny controls.
- Run array and graph Dafny drivers with checked outputs.
- Use the Dafny audit for assumption findings.
- Record per-symbol progress and verifier time.
- Add the default-off Dafny verification pilot.
- Record two verified Dafny programs and six controls.
- Test the external action validator and invalid-action fallback.
- Record the seed-3 guided policy suite.
- Keep STOP across two eight-case seeds.
- Fall back on an unavailable or timed-out guided action file.
- Record the eight-case guided policy suite.
- Keep STOP after the learned scorer matches the simple controls.
- Add the ranked external guided action boundary.
- Fall back to round-robin on stale or invalid actions.
- Replay external decisions without the action file.
- Record the guided held-out policy pilot.
- Declare STOP for the three-case suite.
- Add the seeded-random guided parent policy.
- Add the default-off YARPGen differential corpus.
- Record eight arm64 macOS seeds with matching O0 and O2 hashes.
- Record the runner-fault, compiler-crash, and replay controls.
- Classify a nonzero-seed rejection before a model difference.
- Name the failing seed in the memory report detail.
- Add the default-off ast-grep structural proposal adapter.
- Validate six rules with positive, negative, and rewrite fixtures.
- Record deterministic enumeration, replay, and ten failure controls.
- Record the matrix-spacing decision as NO-GO for lack of a backend.
- Write the compared faster-fork revision and change list in the trusted-base guard.
- Drop the stale faster-fork unavailability text from the CompCert receipt.
- Record the machine-code authors and the private logs in the receipt.
- Add the default-off Elixir HLS co-simulation check.
- Compile the pinned `stream_kernel` fixture and record 2011 vectors with zero errors.
- Record the pinned CIRCT bundle, Elixir series, and Icarus Verilog version.
- Add `--miri-targets` to the memory lane and keep the host target first.
- Prepare and record one Miri sysroot target per selected triple.
- Record target, validity, outcome, and note in every Miri seed cell.
- Keep native memory comparison on the host compatibility cell.
- Require a recorded expected line for a non-host target.
- Add the `target_layout` pointer-width and endianness fixture.
- Read `target_expected_stdout` from memory case manifests.
- Add provenance and alias-model controls to the memory lane.
- Classify a strict provenance cast rejection as detector evidence.
- Require `default` and `permissive` in the memory matrix lists.
- Keep a memory model difference unverified after the native comparison.
- Add the `seed_address_control` allocation-sensitive control.
- Record a seed difference and name the failing seed.
- Pass `COMPILER_LAB_MIRI_SEED` on every Miri run.
- Record completed, unsupported, and unattempted Miri cell states.
- Mark later cells unattempted after a timeout or storage stop.
- Retain a replay descriptor for each failing memory cell.
- Record pointer width, endianness, and data layout per Miri target.
- Add fallible allocation and owned cleanup checks to the Rust 1.100 corpus.
- Track live and peak allocator bytes in the allocator fixture.
- Add the never-type fallback and annotation pair to the 1.100 corpus.
- Add an enum, const, and nullable schema to the JSON Schema lane.
- Retain per-schema generated Rust and case results.
- Add recursive, keyword, collision, and false-schema JSON Schema fixtures.
- Add a generated compile-failure control.
- Add `oneOf`, `anyOf`, default, and absent-versus-null JSON Schema fixtures.
- Record known round-trip mismatches separately.
- Add an `x-rust-type` allowlist and a denied external-type control.
- Record the typify and jsonschema lockfile pins.
- Add a host-versus-pinned LLVM IR reproducibility lane.
- Record clang, opt, llc, and llvm-link identities.
- Compare normalized IR and run output for three C cases.
- Run `opt` and `llc` on both IR files and compare object bytes.
- Link both objects with the pinned clang and compare linked bytes.
- Record the nightly frontend-jobs pilot and receipt.
- Record the incremental frontend-jobs comparison.
- Commit the Veil re-pin receipt and its gate result.
- Build the pinned Physlib and CSLib Lean libraries.
- Build the JVM backend and match two native cases.
- Run all ten conformance fixtures on the JVM backend.
- Add a default-off JVM comparison lane.
- Build the pinned Goose compiler and run the tour sample.
- Retain a Goose CSR probe and its folding control.
- Add a runtime-input Goose CSR comparison.
- Add Goose checkfree positive and negative controls.
- Add a Goose CSR comparison harness.
- Add a `u32 in nodes` CSR arm and invalid-index control.
- Record paired CSR trials and the inconclusive decision.
- Record the Goose CSR replay command and unattributed mechanism.
- Record the Solar solc patch gate.
- Record the clean workspace frontend check.
- Document the clean workspace frontend check.
- Add the default-off Dive TLA+ cross-check.
- Retain the repair and concurrent TLA+ transcriptions.
- Extend the Dive arm to the cache decision model.
- Check allocator shrink content and live bytes in the 1.100 corpus.
- Add the default-off Elixir process-types check.
- Build the machine-code reading fixture and record its gate.
- Add the buildlog reference model and its controls.
- Record the Solar certification platform NO-GO.
- Record the DeCompCert upstream gate.
- Refresh the external artifact gates.
- Add the Rust atomics litmus observations.
- Add the herd7 C11 arm to the litmus lane.
- Add the Cranelift and nightly litmus controls.
- Record the GenMC build gate.
- Record the rules_rs toolchain probe.
- Record the rules_rs lab-toolchain pass.
- Build the rules_rs process wrapper with Cargo.
- Add the default-off rules_rs Bazel adapter.
- Add the CompCert trusted-base guard.
- Record the rules_rs vendor gate.
- Build stock CompCert and match gcc on the demo.
- Record the faster CompCert trusted-base diff.
- Time the stock and faster CompCert benchmarks.
- Record the Soteria bundle gate.
- Record the Soteria entry-point gate.
- Record the Soteria cfg probe.
- Verify the Verus-TLA mutex liveness example.
- Verify the repair liveness skeleton with Verus-TLA.
- Verify the cache liveness projection with Verus-TLA.
- Record the TensorLean upstream gate.
- Record the K framework gate.
- Record the Frostbite artifact gate.
- Record the x4c gate.
- Record the RTL reconstruction gate.
- Record the eBPF runner gate.
- Record the matrix spacing gate.
- Record the FPGA inference gate.
- Fetch only the rules_rs target labels.
- Route the rules_rs arm to the native builder.
- Find the process wrapper binary from the cargo artifact.
- Record the Linux rules_rs prefetch result.
- Fetch the rules_rs dependencies without execution.
- Record the rules_rs self-probe gate.
- Run the rules_rs prefetch and validation on build-host.
- Share the Bazel output base across phases.
- Fetch the direct Cargo reference inputs.
- Record the rules_rs control gates.
- Read the timeout marker from the shared output base.
- Skip the compiler-lab self-probe test phase.
- Gate the rules_rs stale-generation control.
- Mark the rules_rs stale-generation control unsupported.
- Build the pinned Solar and solidity-lean sources on build-host.
- Record the missing Solar certify inputs.
- Build GenMC 0.20.0 with LLVM 21.1.7 on build-host.
- Record the GenMC binary and version.
- Run the litmus lane with GenMC and Miri on build-host.
- Add the cranelift litmus arm.
- Re-run the Veil re-pin on build-host.
- Select the Linux cvc5 library.
- Run the machine-code ELF on build-host.
- Run the Rust 1.100 conformance corpus.
- Pin the Dive 0.1.0 binary on build-host.
- Run the Dive repair check on build-host.
- Run the Dive BuildCache check on build-host.
- Run the Dive cache decision check on build-host.
- Keep the cache decision lasso under fairness.
- Record the Dive cache state count.
- Record the hermetic LLVM pass and the earlier gate in the receipt.
- Add `--replay` for retained debugger bundles without a debugger process.
- Revalidate debugger source, executable, driver, commands, and decoded records.
- Add a frozen-linear guided scorer with fixed weights.
- Replay guided parent decisions and reject corpus divergence.
- Use stable novelty features in the guided decision observation hash.
- Add a guided `--policy` choice with round-robin and novelty-per-cost modes.
- Retain the eligible set, action, parent, reason, and observation digest per trial.
- Record phase timing, queue high-water, search counts, and a continuation decision.
- Add the process-net profile with capacity deadlock and net replay.
- Check swapped, dropped, duplicated, off-by-one, premature, and spurious controls.
- Record child CPU time and its ratio in the incremental report.
- Record per-unit Cargo durations and peak memory in the incremental report.
- Add a prepared path dependency arm to the incremental comparison.
- Add an incremental edit comparison across nightly frontend job counts.
- Record cold, edit, and no-edit builds with flag evidence.
- Add `--frontend-jobs` to the Rust benchmark runner for a nightly toolchain.
- Record the frontend job count and the rustc invocation in the benchmark evidence.
- Add the opt-in llvm-mca block estimate with modeled and observed columns.
- Reject branch blocks, unlisted models, stale blocks, and changed analyzer output.
- Add the opt-in self-profile attachment with raw profiles and exclusive query summaries.
- Verify the pinned reader, toolchain, profiles, and summaries on replay.
- Add the opt-in Rust 1.100 release corpus with seven version-gated fixtures.
- Report `unsupported` below Rust 1.100.0 and keep the default 1.99.0 corpus unchanged.
- Add the guarded-memory profile. It interprets guarded and hoisted artifacts over a finite cache model.
- Add a replayable secret-dependent cache witness, transformation checks, and seven controls.
- Add case schema 2. Its result folds the accumulator after every step into a checksum.
- Re-pin the Veil lane to `578ec0b`, pin Lasso at `7451546`, and record every dependency revision.
- Record the Veil re-pin temporal verdicts, the remaining ProofWidgets compile error, and the unchanged 55 trusted SMT goals.
- Use the pinned Miri toolchain and a fixed system PATH in the memory detector.
- Keep the native Rust build Cargo home inside the session.
- Record the C compiler, Rust linker, and tool paths in the toolchain identity.
- Pin native Rust builds to `LINKER`, and keep `CC` for C build scripts.
- Record a frontend-job pilot with CPU use and per-unit memory for 1, 2, 4, and 8 jobs.
- Sample process-group peak RSS during commands and record it in incremental samples.
- Enable the process-group sampler only for the incremental lane.
- Record Frostbite and its Vine-to-ISA target as unavailable until a public artifact can be pinned.
- Record the Xenos no-tools machine-code claims and the unavailable Sol gate.
- Record the Elixir process-types prototype as unsupported for lack of Elixir 1.20.4.
- Record the Physlib and CSLib Lean builds as unsupported for lack of their pinned toolchains.
- Record the ternary LLM FPGA write-up as an unavailable artifact gate.
- Record the tool-gated issues in the unavailable-target table.
- Log Project Skymetal and the pending rules_rs arm.
- Record the Kamot Lean replay and the Haskell toolchain gate.
- Record the Solar certified-translation receipt and its no-cache gate.
- Record the JVM codegen backend receipt and its nightly lock.
- Record the TensorLean release gate and its README-only pin.
- Record the matrix spacing capability gate.
- Record the Goose toolchain and the missing-lane gate.
- Record the Soteria bounded-invariant gate.
- Record the eBPF lane runtime gate.
- Record the weak-memory litmus checker gate.
- Record the TLA-Verus pilot checker gate.
- Record the K, CompCert, DeCompCert, buildlog, P4, and RTL tool gates.
- Record the JSON Schema generator and missing-oracle gate.
- Record the SQL-to-Rust and hermetic LLVM gates.
- Add the bounded SQL-to-Rust lane with a SQLite oracle.
- Add the bounded JSON Schema-to-Rust lane with an independent validator.
- Add Miri borrow-model and provenance cells.
- Add a Miri seed option to the memory detector.
- Record one memory detector cell per Miri seed, and use seed 0 for native comparison.
- Fail the default-off Veil lane when a verdict, control, or panic differs from its expectation.
- Add schema 2 operand kinds, save slots, narrow 8, 16, and 32-bit steps, masked equality, and select and wide hints.
- Add guarded division and remainder, minimum, maximum, bit counts, and byte swap to schema 2.
- Add the scalar-v2 generation profile, and make it the default for run, generate, guided, and generator-metrics.
- Select scalar-v2 constants from boundary words, and never let a constant make its operation an identity.
- Balance scalar-v2 branch pivots over the inputs, and keep the two branch arms different.
- Give recoverable updates half of the scalar-v2 operation weight, and use the first input as an operand.
- Add the generator-metrics command and committed detection floors for scalar-v2.
- Emit case schema 2 in every run lane.
- Compute wide steps through i128 values in the CLIF and Rust lanes.
- Mark the generated C function noinline, and read its inputs from a volatile table.
- Refuse case schema 2 in the assembly, RISC-V, Verus, and Wasm proof lanes.
- Add Kani bounds for the schema 2 operations, operands, masked branches, narrow steps, and the checksum.
- Add the nightly campaign workflow and its rotating-seed driver.
- Sweep the sixteen remaining lanes in the nightly campaign.
- Add planted Cranelift bug controls that record the cases to detection.
- Check one fixed LLVM wrong-code witness under affected and fixed Clang releases.
- Add a generated runtime C control family for LLVM #124387. Count its detections separately from the fixed witness.
- Call one helper per operation in generated C and C++ for case schema 2, so the optimizer crosses a function boundary.
- Name the compared digests in a retained binding, file, or case-program refusal.
- Run protocol and documentation checks on every pull request.
- Name the codegen file that an unavailable backend lacks.
- Name the contract gap in an unsupported daemon run.
- Name the cause when a daemon fail holds no process.
- Name a daemon tool and its path when it is absent.
- Drop the OS tail from an absent daemon tool directory.
- Refuse a non-default daemon codegen outside daemon mode.
- Name a real daemon failure before its documented skips.
- Name the first failing fixture in a daemon report.
- Name the source in a MIR refusal.
- Name the flag in a checked profile refusal.
- Refuse a non-default VIR stage under another producer.
- Refuse producer option flags under another producer.
- Refuse a producer tool path that names another producer.
- Quote the version text in a churn refusal.
- Pin the snapshot diff count forms.
- Omit the zero counts in a snapshot diff detail.
- Name the snapshot that holds an unsupported schema.
- Name the source in an empty MIR capture.
- Print a conformance fixture name as the CLI spells it.
- Name a corpus manifest refusal in every form.
- Name the corpus project in a single pass.
- Name the cause before the Lean claim limit.
- Name an absent qualification report.
- Name a reduction schema that does not decode.
- Read a missing input as absent in three refusals.
- Name an explicit path in the absent tool detail.
- Name an absent explicit tool path once.
- Read a benchmark baseline before the measurement.
- Name an ELF inventory that fails validation.
- Name an ELF inventory that does not decode.
- Name an absent ELF input without an OS tail.
- Name an absent retained binding.
- Name an absent pair module by its role.
- Drop the OS tail from an absent retained request.
- Drop the OS tail from an absent Rust checkout.
- Name what a wrong Rust commit identity holds.
- Name the compiletest setting that needs its mode.
- Accept feedback on a comparison replay and name its record.
- Name a file as the output parent.
- Name an unusable output directory in every command.
- Read the build-system setup refusal as two sentences.
- Drop the OS tail from an absent source-fuzz bundle.
- Name a source corpus manifest refusal by its path.
- Name a RISC-V capture refusal in every form.
- Name a pinned binary refusal by its path.
- Drop the OS tail from a retained file refusal.
- Drop the OS tail from an absent Verus root.
- Drop the OS tail from an absent Sail proof library.
- Name the claim count and contract in a hardware pass.
- Read a hardware coverage gap as its own sentence.
- Create the capability output parents.
- Keep a capability export output path new.
- Name a dataset case that fails validation.
- Name the remedy for a program that the host cannot execute.
- Align the validate summary with its subcommands.
- Read a replay case refusal as a sentence with its path.
- Name the raw producer receipt when it does not decode.
- Name the retained report path when it does not decode.
- Name the retained header field and both values.
- Name the condition that stops a retained receipt.
- Name the native proof closure path.
- Drop the OS tail from a reduction case refusal.
- Drop the OS tail from a reduction report refusal.
- Drop the OS tail from a bundle config refusal.
- Drop the OS tail from an absent repair manifest.
- Drop the OS tail from an absent proof setup.
- Drop the OS tail from an absent regression source.
- Drop the OS tail from an absent oracle root.
- Name an absent revision sequence without an OS tail.
- Drop the OS tail from an absent dataset case.
- Drop the OS tail from an absent candidate input.
- Refuse a feedback flag without a comparison export.
- Drop the OS tail from a missing program refusal.
- Read the chicken dry-run line as a sentence.
- Read a benchmark probe status as a sentence.
- Name the path of a missing retained receipt.
- Name both digests in a clif checker replay mismatch.
- Name a hardware record that does not decode by its path.
- Name an absent spec source by its path.
- Read a provenance tool refusal as one sentence.
- Name the saved observations in an unsupported regression refusal.
- Read an existing output path refusal as one sentence.
- Give a churn report a detail when its binaries are absent.
- Name the source refusal when a snapshot capture gets a directory.
- Name the snapshot file when a caller passes a directory.
- Keep one cause line in a refused native command detail.
- Name the input and the ABI state in an ABI stop.
- Read a native candidate mismatch as a sentence.
- Give a refused native command detail a subject and a verb.
- Name the unsupported observations in a reduction refusal.
- Read a tool absence detail as a clause.
- Name the stopped input in an ELF detail.
- Read an unusable readelf observation as a clause.
- Name the observed version in a readelf pin refusal.
- Name the checks and backends in a matrix pass.
- Read a synthesis measurement source as a sentence.
- Read two dataset record fields as sentences.
- Read the coverage scope as a sentence.
- Read the revisions timer scope as a sentence.
- Name the event index in a lifecycle case detail.
- Read the dataset deduplication note as a sentence.
- End a present tool detail with a stop.
- Read a present tool detail as a sentence.
- Read the storage stop as one sentence everywhere.
- Read a file identity in the house form.
- Name the path in the checker link and support reads.
- Read a checker artifact in the house form.
- Name the held value in an obligation schema refusal.
- Read the original-obligation manifest in the house form.
- Split the runner tool-need sentence.
- Name the checkout path in a Vermilion refusal.
- Name the VIR file or directory in a Verus output refusal.
- Read the Verus VIR in the house form.
- Name the status when the Verus front end writes no message.
- Name the side in a missing Verus version refusal.
- Name the LLBC output path in a read refusal.
- Name the status when Charon writes no message.
- Read a churn corpus in the house form.
- Name the side and value in a churn version refusal.
- Read a snapshot diff file in the house form.
- Read a snapshot source in the house form.
- Drop the compiler tag from the MIR capture cause.
- Name the id in a repeated query refusal.
- Name the counts in an over-count inventory refusal.
- Name the allowance in an exhausted receipt refusal.
- Read a failed self-probe as a sentence.
- Report an invalid ELF input as a harness error.
- Read an ELF fact cause without a kind label.
- Keep a build-system adapter in the record, not the detail.
- Read a missing pilot producer file in the house form.
- Read a pair request in the cannot-read and cannot-parse forms.
- Read a protocol contract in the cannot-parse form.
- Read a benchmark failure line as a sentence.
- Stand a failing benchmark row apart from its cause.
- Give the workspace context a clause.
- Give the protocol pass sentence a plural subject.
- Name the status when Yosys writes no message.
- Keep a synthesis candidate and stage in the record.
- Report an Icarus build failure as a harness error.
- Name the flag in the protocol depth refusal.
- Keep an equivalence stage in the record, not the detail.
- Refuse a parameter value with a second equals sign.
- Read a missing retained file in the cannot-resolve form.
- Name the fuzz trial file when a bundle lacks it.
- Name the pilot replay files in read refusals.
- Read a missing replay qualification report in the house form.
- Name the provenance tool in its locate refusal.
- Name the certificate replay file in a read refusal.
- Name the pair replay file in a read refusal.
- Name the retained search in a coverage replay read.
- Map a blocked MIR resolution to its own outcome.
- Read a matrix failure and its cause as sentences.
- Read the reduction schemas in the house form.
- Map a corpus tool error to its own outcome.
- Read an unavailable tool as stopped sentences.
- Name a benchmark case size outside its bound.
- Match the ELF input read to the house form.
- Split a blocked translation lane detail into sentences.
- Read a guided storage stop as the session sentence.
- Read setup and storage evidence as sentences.
- Name a stopped isolation probe and its outcome.
- Keep a target stage in the record, not the detail.
- Name the conformance fixtures before the verb.
- Use one sentence for an unusable output parent.
- Name the output parent path when it is unusable.
- Read an existing output path as a path, not a directory.
- Read an absent lab manifest as its own sentence.
- Name the input metadata path in the standard wording.
- Report an absent WasmCert closure before a case limit.
- Name the stopped tool in a native candidate report.
- Apply the caller timeout to the dataset assembler and disassembler.
- Say a silent debugger stop captured no message.
- Split the Kani refusal into sentences.
- Name a Terrane timeout without the absent-evidence label.
- Split a failed artifact detail into sentences.
- Name the byte in an unreadable pair external refusal.
- Name the declared triple and layout in a pair reason.
- Name the input in a source bundle refusal.
- Name the schema, profile, and binding value in an ELF refusal.
- Name the held value in an ELF limit refusal.
- Name the value in an ELF inventory refusal.
- Name the path, size, and limit for a fuzz source over the limit.
- Name the counts in a guided stop detail.
- Name the stopping case in a model lane detail.
- Name the failing backend in a case detail.
- Name the corpus project in a snapshot path refusal.
- Refuse an empty cover signal.
- Separate an empty clock name from an empty reset name.
- Name the value in an initial policy, monitor, or cover refusal.
- Name the index for an empty protocol property.
- Name the assertion for an empty imported property.
- Name the claim for an empty partition identity.
- Name the value in a tensor element or overflow refusal.
- Name both host targets in a build-system refusal.
- Name both releases in a build-system refusal.
- Name the schema in a source-fuzz refusal.
- Name the targets, counts, and evidence in a search refusal.
- Name the evaluator, candidate, and strategies in a search refusal.
- Name the profile, program, and termination in a search refusal.
- Name the seed, counts, and coverage in a search comparison.
- Name the witness index in a search comparison.
- Name the differing entry in a witness record refusal.
- Name the schema or both digests in a semantic replay refusal.
- Name the schema in a reduce refusal.
- Name the case or configuration path in a replay refusal.
- Name both digests in a retained receipt refusal.
- Name the bundle and digests in an incomparable key refusal.
- Name the path and value in a synthesis bundle refusal.
- Name the value in a clock, reset state, or width refusal.
- Name the value in a reset polarity or timing refusal.
- Refuse a parameter with a control character.
- Name both digests in an expected binding refusal.
- Name both values in a replay contract or module refusal.
- Name the malformed parameter and stop at exit 2.
- Stop a retained synthesis request with another target.
- Name the empty candidate selection in both RTL lanes.
- Name both digests in a retained file refusal.
- Name both digests in a closure binding refusal.
- Name the retained counterexample file in an equivalence refusal.
- Agree a one-cycle bound with its count.
- End a benchmark failure detail with one full stop.
- Stop a git source without --allow-git at exit 2.
- Name the edit path and match count in a dependency refusal.
- Name the value in a git source or root-edit refusal.
- Name the project or edit in corpus text refusals.
- Name the path in three corpus manifest refusals.
- Name the path in a relative-path refusal.
- Name both digests in a corpus identity refusal.
- Name the project value in a corpus name refusal.
- Name both values in a corpus manifest schema refusal.
- Name both identities in a compilation mismatch reason.
- Name the repeated workload in a baseline refusal.
- Name both values in an unsupported baseline refusal.
- Name the differing fields in a frozen contract mismatch.
- Name both solver identities in a retained protocol refusal.
- Name both values in a retained protocol digest or bound refusal.
- Name both values in a retained protocol request refusal.
- Name both values in an RTL protocol contract refusal.
- Name the matched observations in a replay pass report.
- Name both values in a baseline comparison reason.
- Name both values in a hardware manifest refusal.
- Name both values in the remaining receipt field refusals.
- Name both values in a receipt binding refusal.
- Treat an invalid replay case as an argument error at exit 2.
- Treat an invalid native case as an argument error at exit 2.
- Name both values in a refused revision sequence schema.
- Name the build-system setup path in its refusals.
- Name the input path in an ELF type or size refusal.
- Name the ELF inventory path and drop its inner stop.
- End a benchmark baseline failure with one full stop.
- Name a single-project corpus pass without the count phrase.
- End a corpus refusal detail with one full stop.
- Name a single-case campaign pass without the count phrase.
- Name a single matrix pass without the count phrase.
- End a process trace refusal with one full stop.
- End a repair protocol trace refusal with one full stop.
- Name the first differing control index in a refused replay.
- Name both values in a refused qualification replay.
- Name the qualification report path in its refusal.
- End a cache trace refusal detail with one full stop.
- Add the compiletest report outcome and detail.
- Add the dirty-checkout cause to the compiletest detail.

- Name the Kani archive path in its refusal.

- End a revision refusal detail with one full stop.

- Name the pilot contract path in its refusal.

- Name the translation case path in a schema refusal.

- Name the compiletest refusal cause in detail.

- Name the refused compiletest filter path.

- Name the daemon tool directory in its refusal.

- End an RTL equivalence observation detail with one full stop.

- End hardware coverage gaps and admission reasons with one full stop.

- Mark a structurally invalid hardware receipt invalid in inspection.

- Name the ELF inventory path in its refusal.

- Name the hardware manifest path in its refusal.

- Refuse a corpus manifest schema mismatch as an invalid input with its path.

- Name the pair request path in its refusals.

- Name the case path in a semantic coverage schema refusal.

- Name the storage budget in a self-test stop detail.

- Name the storage budget cause in the report detail on a stop.

- End a repair refusal detail with one full stop.

- End a CLIF checker mode detail with one full stop.

- End an LLVM translation lane detail with one full stop.

- End a native-candidate replay refusal with one full stop.

- Keep a child check error in the matrix detail when its report is absent.

- End MIR capability, revision row, and RISC-V result details with one full stop.

- End a hardware claim reason with one full stop.

- End the unproved native-candidate detail with one full stop.

- End protocol and comparison property reasons with one full stop.

- End each target observation detail with one full stop.

- Name the result on a Verus artifact pass.
  End a Verus artifact refusal with one full stop.

- End an ecosystem refusal detail with one full stop.

- End a RISC-V proof detail with one full stop.

- End an ELF facts detail with one full stop.

- Name the capture and diff counts in a snapshot report.

- Name the stages on a target pass.

- Name the check and backend counts on a matrix pass.

- End a Terrane detail with one full stop.

- Name the first failing revision in the report detail.

- Correct the snapshot guide: a stable capture reports `unsupported`.
  Add a contract test that runs the stable refusal and checks the detail.

- End a MIR and snapshot detail with one full stop.

- End a build-system detail with one full stop.

- End a native-candidate stop detail with one full stop.

- End a reduction status with one full stop.

- Record a campaign detail with its case counts or its first outcome.
  Share the count helper with guided reports.

- Record the guided case and corpus counts in `guided.json`.
  Name the first stop cause when a campaign does not pass.

- End a pipeline, target, or matrix detail with one full stop.

- Name the case count and the identity checks on a memory pass.
  Route a memory refusal detail through the shared sentence rule.

- Capture corpus manifests once before session creation.
  Retain exact input bytes and execute the validated dependency revisions.
  Preserve canonical roots for regular files and symbolic-link aliases.

- Check debugger observation type on the opened file before JSON decode.
  Use nonblocking Unix opens and refuse final symbolic links.
  Preserve missing records and native process outcomes.

- Check shared case input type and size on the opened file.
  Use nonblocking Unix opens to refuse substituted FIFOs without a writer.
  Bound reads by one MiB plus one byte and preserve regular-file aliases.

- Reject invalid or unknown UTF-8 stdout before corpus workspace metadata admission.
  Preserve genuine replacement characters and native process records.

- Decode native candidate cases from their retained input bytes.
  Use one shared decoder for case parsing and validation.
  Do not reopen the source case after capture.
  Preserve schema refusal and source-path error context.

- Refuse nonregular native-candidate inputs before the bounded read.
  Use nonblocking Unix opens so FIFO metadata needs no writer for refusal.
  Preserve regular-file aliases and byte limits.

- Refuse incomplete or invalid UTF-8 build evidence for daemon compiler selection.
  Hidden Cargo fallback text cannot establish a verified daemon result.
  Preserve complete one-MiB captures, execution values, and native resource outcomes.

- Reject incomplete MM0 stdout or stderr before proof and invalid-control classification.
  Reject unknown or invalid UTF-8 evidence before text classification.
  Preserve complete one-MiB captures, native resource outcomes, and process records.

- Check MM0 input type and size on the opened file.
  Use nonblocking Unix opens to refuse FIFOs without a writer.
  Preserve regular-file symbolic-link aliases and byte limits.

- Bound MM0 input reads by the byte limit plus one.
  Reject file growth beyond the limit before admission.
  Preserve complete input at the exact byte limit.

- Preserve native timeout and storage outcomes during MM0 checker identity authentication.
  Keep resource verdicts ahead of dependent unavailable checks.
  Preserve independent refusal and unsupported outcomes, process records, and command archives.

- Reject Alive2 text verdicts without a normal process exit.
  Preserve counterexample classification after normal zero and nonzero exits.
  Keep signal records and native timeout or storage outcomes intact.

- Reject invalid or unknown UTF-8 before Alive2 text classification.
  Apply the shared gate to LLVM translation and optimization-pilot claims.
  Preserve genuine UTF-8, raw process evidence, and native resource outcomes.

- Reject invalid or unknown UTF-8 evidence before independent Lean checker text classification.
  Apply the gate to Nanoda, official export checking, and fresh producer replay.
  Preserve genuine UTF-8, raw process evidence, and native resource outcomes.

- Bind Nanoda checker results to the generated configuration bytes and SHA-256 identity.
  Reject changed, missing, or nonregular configuration files and clear axiom-audit qualification.
  Preserve original settings, observed verdicts, process records, same-byte rewrites, and native resource outcomes.

- Reject incomplete independent Lean checker captures before proof or invalid-control classification.
  Preserve exact-bound captures, native resource outcomes, and raw process records.
  Apply the same rule to Nanoda, official export checking, and fresh producer replay.

- Reject incomplete Alive2 stdout or stderr before proof and counterexample classification.
  Preserve complete one-MiB captures and timeout or storage-limit outcomes.

- Compare revision stdout and stderr against exact expected UTF-8 bytes.
  Apply the same rule to recorded cache traces and their execution archives.
  Reject lossy matches and unknown encoding without changing expected native exit codes.

- Preserve UTF-8 state and raw bytes across native stderr redirection.
  Restore stdout byte evidence with its text and prevent false empty-stderr claims.
  Preserve native process outcomes and the file-backed stderr record.

- Check memory input type and size on the open file handle.
  Use nonblocking Unix input opens and reject final symbolic links.
  Refuse substituted FIFOs before detector setup, including FIFOs without a writer.

- Limit memory input reads to one MiB plus one byte.
  Reject larger inputs before detector setup, even when a file grows after its metadata check.
  Preserve complete UTF-8 input at the byte limit.

- Preserve explicit UTF-8 capture state and exact non-UTF-8 output bytes in process records.
  Compare memory detector and native outputs against exact expected UTF-8 bytes.
  Exclude lossy display text and unknown legacy encoding from exact acceptance.

- Import memory cases from the exact captured manifest bytes and resolved source directory.
  Prevent a later input replacement from changing admitted cases, contracts, or expected output.
  Preserve the captured manifest in refusal reports.

- Reject new target sysroot library entries outside the frozen codegen selection before native stages and final acceptance.
  Preserve same-byte aliases, process records, and resource outcomes.

- Retain selected sysroot entry paths in codegen identities.
  Reject library aliases that change to different bytes. Preserve canonical backend, compiler, and GCC library paths.

- Check recorded codegen sysroot library digests at native boundaries and before final acceptance.
  Reject changed, missing, or nonregular libraries as `harness_error`. Preserve aliases and resource outcomes.

- Check frozen memory codegen backend and optional library bytes at native boundaries and before final acceptance.
  Reject changed, missing, or nonregular libraries as `harness_error`. Preserve valid aliases, raw process records, and resource outcomes.

- Bind native memory comparisons to frozen reference and candidate compiler digests.
  Reject changed, missing, or nonregular compilers before the next native stage.
  Preserve original identities, completed observations, resource outcomes, and native result order.

- Add `validate optimization-pilot` for one retained graph and LLVM optimization experiment.
  A frozen contract binds the original graphs, interface, target, backend, workload, evidence policy, decision rule, and controls.
  Report graph rewrite, graph-to-LLVM lowering, LLVM pair, LLVM optimization, and native-artifact edges with separate semantic and concrete statuses.
  Replay fold certificates independently, check LLVM relations with the pinned Alive2, and submit each module pair to `llvm-pair`.
  Compare pinned machine code and kernel samples. Identical code never counts as a speedup.
  Refuse eligibility for a missing required edge, even when every native sample agrees. Replay retained runs without the producer.

- Add the optional `relax-host` package: a command host around the pinned Makepad Relax library at `5441582`.
  Record the source, host bytes and source, bundled standard library tree, library provenance, and bootstrap compiler in an identity manifest.
  Install the Relax license and the standard library credits. Add the x86-64 Linux `relax` shell.

- Add `validate relax` for generated scalar cases under the pinned Relax host, compared with the evaluator and a direct rustc reference.
  Count an execution only with Relax's runtime marker, the run's nonce, and the driver's compile summary.
  Compare the `default` and `o3-off` profiles on identical inputs and report the `interpreter` profile's support from a probe.
  Keep separate outcomes for missing tools, rejection, compiler failure, execution failure, wrong results, malformed output, timeouts, and stale evidence, with a control for each.
  Bind each execution to its source, standard library, host, target, and configuration, and replay retained subjects.

- Add `validate relax-live` for Rust counterparts of four scenarios from Noble's live-update corpus under one Relax process.
  Classify each run under a frozen Relax profile and relate it separately to each dimension that Noble anticipates.
  Retain raw streams, exact edits, order, selected versions, effect prefixes, timing, and memory samples.
  Evaluate the checked-before-execution policy of issue 189 under the `default` and `check-first` admission settings.
  Check wrong-version, stale-evidence, premature-retirement, edit-binding, and profile mutations, and replay retained edits.

- Add `validate mm0-certificate` for caller-frozen MM0 certificates. Pin MM0 `0d414c0bfdaaeb7fea571895127abc1fa5a3d956` and a parser-enabled `mm0-c` build through Nix.
  Authenticate the closure, the flattened specification, every axiom declaration, the caller definitions, and the wrapping-I64 interpretation.
  Reconstruct each endpoint and fold claim from the exact Noble subject bytes. Name the checker stage of each rejection.
  Keep refused, unsupported, unavailable, timeout, resource-exhausted, tool-failure, checker-disagreement, and control failures nonaccepting.
  Run 23 required controls in every admission, including the MMB Sorry opcode, an arbitrary-proposition axiom under two names, a `NO_PARSER` build, and resource exhaustion.
  Record generation and checking costs, and recommend continuing the opt-in profile without expansion.

- Check frozen detector compiler bytes before AddressSanitizer admission.
  Bind Miri screening to compiler, Cargo, Miri, and Cargo Miri identities.
  Reject changed, missing, or nonregular frozen tools as `harness_error`. Preserve valid tool aliases and raw process records.
  Stop later case work after detector or native timeout and storage stops.

- Bind Miri package manifests to generated bytes, frozen BLAKE3 digests, and byte counts.
  Reject changed or nonregular manifests before detector and native admission. Preserve process records and resource-stop outcomes.

- Bind retained LLDB command files and encoded inspection queries to frozen paths and BLAKE3 digests before successful acceptance.
  Reject changed, missing, or nonregular commands as `harness_error`. Preserve decoded observations and actual process-stop outcomes.

- Bind retained LLDB driver paths to frozen BLAKE3 digests before successful acceptance.
  Reject changed, missing, or nonregular drivers. Preserve decoded observations and actual process-stop outcomes.

- Check frozen debugger tool bytes before inspection and successful acceptance.
  Reject changed, missing, or nonregular tools as `harness_error`. Preserve tool aliases and actual process-stop outcomes.

- Reject nonregular LLDB observation files before JSON decoding.
  Preserve process-failure and resource-stop outcomes. Prevent FIFO decode hangs and reject symbolic-link receipts.

- Preserve complete multiline ICE messages in exact source-fuzz failure identities.
  Reject changed continuation values during replay, reduction, and regression export. Reuse panic message boundaries.

- Preserve complete multiline panic messages in exact source-fuzz failure identities.
  Reject changed continuation values during replay, reduction, and regression export. Keep query and backtrace boundaries separate.

- Preserve location-like diagnostic values in exact source-fuzz failure identities.
  Normalize source positions only in rustc panic headers. Keep message, query, and signal values exact.

- Preserve internal diagnostic whitespace in exact source-fuzz failure identities.
  Reject changed message and query values during replay, reduction, and regression export. Keep source-position normalization.

- Reject debugger frame lines outside the frozen fixture source.
  Retain decoded observations and name the valid line range. Preserve process-failure outcomes.

- Reject incomplete source-fuzz compiler output as exact failure evidence.
  Preserve complete captures at the bound, raw process records, and resource-stop outcomes.

- Check retained source-fuzz dependency identities after compilation. Reject changed, missing, or nonregular dependencies without compiler-defect claims.
  Preserve process records, resource-stop outcomes, and the last verified reduction child.

- Use Rust-compatible filenames for source-fuzz rlibs. Preserve logical dependency names and saved replay paths.

- Bind source-fuzz screens, trials, and final reduction replays to retained source bytes.
  Reject source identity errors without compiler-defect claims, and preserve resource-stop outcomes.

- Bind debugger fixture source to its frozen BLAKE3 digest and byte count after compilation and before inspection acceptance.
  Reject missing, changed, or nonregular source as `harness_error`. Preserve decoded observations and process outcomes.

- Verify the final Rust source reduction with a fresh bounded compiler call and the complete saved ICE failure.
  Retain original, best, and final replay trials. Preserve reduction resource outcomes in replay and campaign reports.

- Check retained debugger executable bytes before acceptance. Reject missing, changed, or nonregular artifacts as `harness_error` without loss of decoded observations or process outcomes.

- Bind memory detector, reference, and candidate executables to retained file identities. Reject changed or missing artifacts without compiler-defect claims, and preserve resource-stop outcomes.

- Preserve Unix signals, platform identity, and the OS core-dump flag in process records. Bind schema-2 source replay to exact termination and diagnostics.
  Keep resource stops distinct and legacy trials unsupported for exact replay. Core-dump policy does not change failure equivalence.

- Check the normal memory detector rejection exit. Reject signals and unexpected codes without compiler-defect claims. Record exit code 1 and set it explicitly for ASan.

- Reject truncated memory detector observations. Keep validity unknown and report unverified without native comparison. Preserve raw process results and resource-stop outcomes.

- Verify frozen memory source bytes at compilation and execution boundaries. Reject changed, absent, symbolic-link, or oversized sources without compiler-defect claims, and preserve resource-stop outcomes.

- Reject unexpected stderr from successful memory detector executions. Keep those cases unverified and retain their process output without native comparison.

- Fix memory comparisons across optimization levels. Enable debug assertions and overflow checks for detector and native runs, and retain those flags in failure replay.

- Reject duplicate debugger breakpoint IDs before acceptance. Preserve distinct nonconsecutive IDs and name the identity check in reports.

- Bind schema-3 debugger observations to the SB target executable path and SHA-256 digest. Reject absent identities, changed files, and decoder version mismatches.

- Retain debugger observations after nonzero exits, signals, and timeouts. Keep process failures distinct from invalid or absent observation records.

- Inspect source-fuzz macro tokens instead of rendered text. Admit literal text and identifier comparisons, and reject raw include spellings before compilation.
  Remove the incidental source-text asset scan.

- Validate debugger local integer kinds and widths. Retain SB type facts in driver records and preserve native type aliases.

- Bind debugger observations to the selected compiler target. Reject malformed or mismatched target profiles and preserve native Rust and LLDB spelling aliases.

- Preserve debugger version timeouts and storage stops. Name process status, exit state, and the first diagnostic in failed-command details.

- Export bounded ELF facts and reviewed queries over exact retained inputs. Keep duplicate provider matches separate from runtime bindings. Retain command archives and enforce shared work and final storage limits.

- Add checked native Cranelift profiles with actual allocation-checker evidence, spill-pressure qualification, damaged-allocation controls, and bound replay. Keep ordinary measurements separate.

- Add bounded U8 tensor-memory checks for asynchronous readers, view aliases, storage reuse, reset, and cross-stream completion. Retain counterexamples and producer-free replay.

- Add a bounded exact-rational Gibbs reference with independent conditional and transition checks. Retain phase versions, seeded execution, refusal controls, and producer-free replay.

- Add bounded wrapping-u32 matrix schedules with independent contribution and resource checks. Retain native binaries, paired timings, substitution controls, and producer-free replay.

- Refuse `llvm.powi` before native pair replay. Report unsupported rounding and NaN choices instead of false refinement failures.

- Keep RTL protocol cover refusals in the report. Omit witness data when the solver supplies no concrete model.

- Qualify a pinned Fursoy FIFO at 8-bit width and depths 1, 2, and 3. Retain bounded safety, reachability witnesses, source mutations, and raw-state replay.

- Admit one-entry FIFO protocol contracts and retain public signal values for concrete counterexample and cover replay.

- Qualify pinned Fursoy SRA and SRAW through separate all-input obligations and raw RTL simulation. Retain source mutations, concrete solver witnesses, checker identities, and self-contained replay.

- Add the `signed-scale-word` RTL contract and controlled output-equality miters. Replay concrete counterexamples and keep missing proof results unverified.

- Add a pinned Fursoy CSR trap corpus with an independent privileged-ISA contract. Retain corrected and mutation companions, bounded traces, and replay inputs. Keep finite agreement separate from formal equivalence.

- Add a pinned Fursoy Zbb decoder corpus with independent encoded-instruction checks. Retain corrected and mutation companions, execution witnesses, and replay inputs. Keep sample agreement separate from formal equivalence.

- Check LLVM power operands before native pair replay. Preserve negative bases with integer exponents and refuse possible NaN results.

- Check LLVM sine and cosine operands before native pair replay. Preserve finite scalar constants and refuse possible NaN results.

- Check LLVM exponential and logarithmic operands before native pair replay. Preserve safe constants and refuse possible NaN results.

- Accept one optional sign in literal RTL port bounds. Use checked magnitude arithmetic and preserve overflow refusals, exact source bytes, and replay bindings.

- Accept underscore separators in literal RTL port bounds with checked decimal arithmetic. Preserve identifier refusals, width overflow checks, and replay source bytes.

- Match bare and escaped RTL module names by logical identity. Preserve request spelling, source bytes, and exact identifier boundaries.

- Count all literal packed RTL port dimensions with checked multiplication. Reject unpacked port arrays before source or netlist execution.

- Check LLVM canonicalization operands before native pair replay. Preserve non-NaN constants and reject unsafe NaN sign comparisons.

- Bind RTL comparisons to declared reference semantics. Reject incomplete reference declarations before ranking. Comparison key digests change.

- Bind RTL comparison keys to declared input domains and port layouts. Reject missing or blank declarations before ranking. Comparison key digests change.

- Apply scalar operand checks to LLVM `rint` and `nearbyint` calls before native pair replay. Preserve nearest-even results for non-NaN constants.

- Check LLVM rounding-intrinsic operands before native pair replay. Preserve constant non-NaN scalar results and reject NaN, variable, or vector operands.

- Apply intrinsic operand checks to base names for FMA, saturating shifts, and poison-flag intrinsics. Preserve the existing checks for overloaded names.

- Check LLVM minimum and maximum intrinsics before native pair replay, including `llvm.minimumnum` and `llvm.maximumnum`. Apply the same operand rules to base names and overloaded names. Reject NaN and variable operands before driver creation.

- Use source tokens for RTL port declarations and literal range bounds. Ignore comments, strings, identifier lookalikes, and local function or task ports.

- Use complete source tokens for RTL module boundaries. Ignore comment, string, and identifier lookalikes without changing retained source bytes.

- Accept tabs and line breaks in RTL module headers through one shared reader. Preserve exact keyword and name boundaries, source bytes, and compiler refusals.

- Accept compact parameter headers in both RTL admission lanes. Treat `#` as a module-name boundary without accepting longer identifiers.

- Apply frozen shared parameters to RTL synthesis references before equivalence checks. Preserve replay configuration and report reference elaboration errors as harness errors.

- Check LLVM floating-point width conversions before native pair replay. Preserve non-NaN scalar constants and reject possible NaN results.

- Check LLVM square-root operands before native pair replay. Preserve nonnegative scalar constants and reject possible NaN results.

- Check RTL port ranges before source and netlist simulation. Reject width overflow and invalid bracket spans without a panic. Name unsupported declarations instead of an absent port.

- Connect RTL contract ports by name in source and netlist simulations. Preserve named-port semantics across declaration orders.

- Use selected tops in RTL source and netlist simulations. Retain domain requests and source closures so replay outputs support repeated replay and comparisons.

- Match frozen RTL contract IDs, module names, and ordered parameters to their bound requests. Reject contradictions without changing coherent comparison keys.

- Reject incomplete RTL comparison contract keys before ranking. Keep complete contract declarations and their comparison digests unchanged.

- Bind RTL comparisons to the retained Yosys executable and simulation-model digests. Exclude changed identities and reject missing or invalid digests.

- Reject RTL comparison bundles with blank trust-boundary declarations before ranking. Keep valid declaration text unchanged.

- Check LLVM binary floating-point operands before native pair replay. Preserve finite scalar constants and reject possible NaN results.

- Check LLVM fused multiply-add operands before native pair replay. Preserve finite constants and reject NaN, infinite, variable, or vector operands.

- Check NaN-sensitive LLVM minimum and maximum operands before native pair replay. Preserve exact constant non-NaN scalar calls.

- Record both guided baseline counts from the first retained case under every retention policy. Preserve those counts as later cases extend coverage.

- Reject guided semantic-only retention with a zero witness-search budget before compiler preparation. Do not substitute compiler-region retention.

- Reject LLVM stack-save and stack-restore intrinsics before native pair replay. Keep stack-state operations outside the memory-free profile.

- Exclude RTL synthesis counts without a measurement source from comparison percentages and Pareto results.

- Reject LLVM runtime and UBSan check policy intrinsics before native pair replay, without numeric failure claims from compiler policy choices.

- Reject `llvm.experimental.widenable.condition` before native pair replay, without numeric failure claims for compiler-selected boolean results.

- Reject non-intrinsic external references before LLVM pair replay, without numeric failure claims from different host process states.

- Reject LLVM register access intrinsics before native pair replay, without numeric failure claims from separate process register states.

- Check LLVM saturating shift counts before native pair replay. Preserve bounded scalar calls and reject counts outside the supported profile.

- Reject LLVM `afn` flags before native pair replay, without numeric failure claims for approximate function results.

- Reject unsupported attributes on referenced LLVM function declarations before native pair replay, without numeric failure claims from `noreturn` returns.

- Reject unsupported LLVM entry attributes before native pair replay. Resolve referenced attribute groups without changing source bytes.

- Reject LLVM `arcp` and `reassoc` flags before native pair replay, without numeric failure claims for allowed floating-point rewrites.

- Reject LLVM `nsz` flags before native pair replay, without numeric failure claims for allowed zero signs.

- Reject LLVM `contract` flags and `llvm.fmuladd` calls before native pair replay, without numeric claims from optional fused operations.
  Keep block comment text outside flag and call checks.

- Reject retained RTL source roles that do not match their reference or candidate inventories before replay or comparison.

- Reject LLVM integer rounding intrinsics before native pair replay, without numeric claims for out-of-range results.

- Reject LLVM fixed-point multiplication intrinsics before native pair replay, without numeric claims for overflow or unspecified rounding.

- Reject LLVM fixed-point division intrinsics before native pair replay, without numeric results for undefined divisions.

- Reject LLVM `nofpclass` constraints before native pair replay, without numeric poison samples.

- Reject RTL comparison evidence without a matching retained source implementation before ranking.

- Reject range constraints on referenced LLVM function declarations before native pair replay, and keep unused declarations.

- Reject LLVM body-level range metadata and call attributes before native pair replay, without numeric poison samples.

- Reject empty retained RTL reference source inventories before replay or comparison, even when request bindings match.

- Reject LLVM hardware counter intrinsics before native pair replay instead of comparing independent counter samples.

- Reject LLVM `ptrtoint` before native pair replay instead of comparing process-specific pointer representations.

- Reject repeated RTL comparison bundle paths before duplicate search entries reach the Pareto frontier.

- Reject LLVM `nnan`, `ninf`, and `fast` flags before native pair replay, without numeric poison samples.

- Reject LLVM `fptosi` and `fptoui` before native pair replay, without numeric poison samples.

- Reject LLVM `extractelement` and `insertelement` without constant in-range indices before native pair replay.

- Check poison flags for `llvm.abs`, `llvm.ctlz`, and `llvm.cttz` before native pair replay, and keep false-flag calls.

- Reject `llvm.assume` before LLVM pair replay, even when `permitted_externals` lists it.

- Reject LLVM `disjoint`, `nneg`, and `samesign` flags before native pair replay, without numeric poison samples.

- Reject RTL synthesis bundles with duplicate netlist records for one implementation before comparison ranking.

- Reject unsupported retained RTL request schemas before replay or comparison, even when request bindings match.

- Reject external retained-file links before RTL comparison, and limit replay to files inside its bundle.

- Reject unsafe LLVM division and remainder divisors before native pair replay.

- Reject RTL comparison records without complete passing observations for their own implementation.

- Compare RTL implementations by retained candidate index instead of source file count.

- Reject LLVM pair shifts without a constant amount below the scalar integer width before native replay.

- Reject LLVM `nuw`, `nsw`, and `exact` flags before native pair replay, without numeric poison samples.

- Name the key mismatch when every RTL comparison candidate bundle is incomparable.

- Bind each ranked RTL comparison value to its retained record.

- Preserve original record positions in RTL comparison frontiers and dominated sets.

- Reject RTL comparison records with an empty or different measurement stage.

- Reject RTL comparison records when their measurement and retained netlist counts disagree.

- Reject LLVM variadic argument state operations before pair replay, including quoted and escaped intrinsic names.

- Reject masked, vector-predicated, and strided LLVM memory intrinsics before pair replay, including quoted and escaped names.

- Read LLVM definition headers with lexical tokens across tabs, line breaks, and comments.

- Read LLVM formal parameters with lexical delimiters, without splitting quoted names or reading calls in an inline body.

- Compare decoded LLVM definition entry names with the request before native replay.

- Compare decoded LLVM target declaration strings, without changing retained module bytes.

- Reject atomic memory and fence instructions before LLVM pair replay, without rejecting names, labels, or comments.

- Reject LLVM memory intrinsics before pair replay, and keep unused declarations outside function body checks.

- Reject explicit LLVM `poison` and `undef` values before native replay, including symbolic literals used by `freeze`.

- Reject inline assembly and module assembly before LLVM pair replay, without rejecting names, labels, or comments.

- Reject unsupported LLVM integer parameter attributes before native replay, without rejecting supported attributes or local names.

- Count actual LLVM function definitions before replay, without counting comments or quoted data.

- Read actual LLVM target declarations, reject repeated declarations, and ignore comments or quoted data.

- Ignore comments and quoted names when LLVM pair admission checks restricted opcodes.

- Check quoted and escaped LLVM external names against the permission list before replay.

- Match LLVM opcode boundaries across whitespace and type punctuation without rejecting local names or labels.

- Check first-line LLVM body instructions before native replay.

- Check the full LLVM definition prefix before native replay, and reject unsupported calling conventions.

- Reject LLVM pair modules whose argument or result types differ from the request.

- Call each declared LLVM entry through a separate retained replay driver.

- Reject missing, extra, malformed, and out-of-range LLVM pair replay output before any comparison.

- Refuse a self-test manifest that is not a file.

- Refuse an RTL equivalence source that is not a file.

- Name the formal transition contract in a refusal.

- Refuse a semantic case path that is not a file.

- Refuse a replay or reduction bundle that is a file.

- Read the Terrane detail as separate sentences.

- Report a missing RISC-V proof library as unavailable.

- Name the resolved proof source path in a refusal.

- Keep no detail field on a benchmark row that passed.

- Keep a shared benchmark row failure kind at the top-level outcome.

- Compare every compiler path and the backend selection in a benchmark baseline.

- Compare the cache mode of a benchmark baseline and a current run.

- Name an absent capability program without the lane prefix.

- Name the cause of blocked LLVM translation lanes in the report.

- Name the outcome on each guided trial.

- Name the outcome, the verdict, and the cause on each campaign result.

- Name the outcome, the verdict, and the cause in each executed bundle report.

- Read the replay cause as one sentence.

- Name the outcome, the verdict, and the first cause in a replay report.

- Name the baseline comparability digest on a key refusal.

- Reword a comparison refusal for a bundle without its netlist.

- Read an absent comparison candidate as its own sentence.

- Keep one period in a joined protocol refusal.

- Route an RTL synthesis observation detail through the sentence helper.

- Route an RTL equivalence observation detail through the sentence helper.

- Name the conformance fixtures on a builtin pass.

- End a joined hardware refusal with one full stop.

- Route the regression bundle detail through the sentence helper.

- Name the regression predicate verdict in the report detail.

- Route the provenance details through the sentence helper.

- Route five more lane details through the sentence helper.

- Route a proof lane error detail through one sentence helper.

- End the native exit detail with a single full stop.

- Print the self-test outcome name, and keep a self-test detail.

- End four more lane details with a full stop.

- Join the absent tool names with "and" and end the Kani detail with a stop.

- End a benchmark, lifecycle, or corpus pass detail with a full stop.

- End a declared control detail with a full stop.

- End a semantic coverage detail with a full stop.

- Name the absent synthesis report path on a comparison refusal.

- Name the comparison row list in the benchmark guide.

- Name the storage cause without an internal bracket, and keep a report detail.

- Name the first observation outcome on a failed guided case line.

- Name the status and the exit state on a refused build-system or Kani command.

- Document the unverified case count in the campaign report guide.

- Keep an unreached cover or a shallow bound at unverified in the protocol lane.

- Refuse a repeated RTL or harness input in the protocol lane.

- Name the comparison count on a passing native candidate.

- Name the first non-pass outcome on a replay line.

- Count an unresolved campaign case apart, and exit successfully only on a pass.

- Name the process status on a proof stage and on a Buck or Bazel command.

- Name the exit state of a refused native candidate command.

- Give the teacher corpus a detail and the shared outcome names.

- Keep a message on a refused tool line, and trim its detail.

- Name the project count on a passing corpus run.

- Keep the Terrane runtime cause in the top-level detail.

- Keep the MIR source preparation outcome when the preparation fails.

- Name the first non-pass outcome on each campaign case line.

- Match each guided case count to its noun.

- Keep the netlist testbench free of parameter overrides, because synthesis already applied them.

- Join the incompatible benchmark baseline reasons as sentences.

- Name the first failing benchmark row, and print each row outcome in snake_case.

- Keep an empty benchmark selection unverified.

- Name the row count in a benchmark pass detail.

- Keep one period between the sentences of a joined hardware refusal.

- Name a rejected hardware receipt claim that the request does not require.

- Separate a claim outside the hardware contract from a claim that the request does not require.

- Refuse a repeated conformance fixture name.

- Trim a padded tool program name in both RTL lanes.

- Trim a padded module name, and refuse an empty one, in both RTL lanes.

- Trim shared RTL parameters, and classify an undeclared parameter as a harness error.

- Name the case count in a lifecycle pass detail.

- Normalize a stored assertion diagnostic before the comparison.

- Name the outcome in a regression predicate report.

- Name the outcome in the corpus report, and name a failing project.

- Name the outcome in the reduction report.

- Name the outcome in the guided report.

- Name the campaign outcome in campaign.json.

- Name the outcome in the self-test report.

- Name the trial, seed, and failure kind in a source-fuzz replay pass.

- Name the trials and eligible screens in a source-fuzz campaign pass.

- Report a comparison with no admitted candidate as unverified.

- Report a semantic search with an unresolved location as unverified.

- Name the acceptance cases in a repair-protocol pass.

- Name the matrix outcome, and the child report names its own outcome.

- Name the conformance outcome and the fixture runs that passed or failed.

- Name the cases and generated states in a cache-protocol pass.

- Name the MIR report outcome and the flags that a probe refused.

- Name the revision count and the cache protocol check in a revisions pass.

- Name the differing part in an isolation refusal and the case count in a pass.

- Name the passing stages and the unsupported metrics in an RTL-synthesis pass.

- Name the simulation and equivalence evidence in an RTL-equivalence pass.

- Report a shallow RTL-protocol check as unverified, and print the report outcome.

- Name the checked bound and the retained counterexample in RTL-protocol refusals.

- Name the compiler, target, and stderr line in Verus-artifact refusals.

- Name the role, signedness, overflow rule, and shape in hardware refusals.

- Name the schema, kind, profile, and probe in LLVM-lane refusals.

- Name the mode, address, bound, and range in RISC-V capture refusals.

- Name the escaping source and the upstream control in binary-proof refusals.

- Name the target, code address, and search bound in assembly-proof refusals.

- Name the setup path, the declared tool, and the source in build-system refusals.

- Quiet a diagnostic line on stderr as well.

- Send every verdict line through one quiet writer.

- Keep a lane quiet when the reader closes the output pipe.

- Name the first failing check in a joined matrix detail.

- Report a stable-compiler snapshot refusal as unsupported, not unverified.

- Carry the caller dump filter into the MIR capability probe.

- Carry the child cause into a matrix detail and name the blocked MIR prerequisite.

- Mirror the pipeline error and the source-fuzz replay cause in detail.

- Name the absent spec project and the first failing build adapter.

- Name the netlist-less bundle and its outcome in a comparison refusal.

- Name the first failing synthesis observation at the top level.

- Mirror the memory error in a top-level detail and name detector_setup.stderr.

- Mirror the repair external cause in a top-level detail.

- Name the absent reference flag and the file that is not a synthesis bundle.

- Name the first failing target stage and the absent library path.

- Name the millisecond bound in a Terrane timeout detail.

- Drop the empty `detail` field from a passing isolation report and from each passing case.

- Name the first candidate cause in the RTL equivalence report detail.

- Name the kernel and compiler-identity records in their refusals.

- Name the case record in a regression decode refusal.

- Label an undecodable regression record a harness error and name it in `detail`.

- Name the bundle in a regression refusal that finds no record.

- Record the cause under `detail` in the provenance, corpus, and revisions reports.

- Read an empty checkout directory as absent in the tools record.

- Name the absent tools in the tools report detail, and read a binary that cannot start as absent.

- Record a snapshot capture error under `detail`, where every reader looks.

- Name the record in a source-fuzz replay refusal.

- Record the build-system error under `detail`, where every reader looks.

- Name the executable in a refused LLDB inspection.

- Name the dated detector toolchain and the unsupported host in memory refusals.

- Name the first error line of a failed Miri sysroot setup.

- Bind the semantic evaluation count and labels to a fresh search.

- Bind a retained semantic seed to the case seed.

- Bind the retained witness record to the semantic replay.

- Record the retained bundle in an LLVM pair replay report.

- Name the changed part in an LLVM pair replay refusal.

- Name the first dirty path in a checkout error.

- Name the checkout revision and the pin in a mismatch error.

- Report a failed checkout identity command as a harness error.

- Name the absent Rust checkout or suite path in a conformance error.

- Join hardware refusal reasons as sentences, and say an absent claim.

- Refuse a protocol contract that declares no safety property or cover.

- Join protocol refusal reasons as separate sentences.

- Keep the child lane's outcome in a matrix record, and label each failing check.

- Name the failing checks in a failed matrix report.

- Name the refused flags in a MIR flag-probe detail.

- Refuse a malformed corpus manifest as an invalid input.

- Refuse an absent corpus manifest as an invalid input.

- Say one evaluation in a semantic budget stop.

- Say one program location in the semantic coverage detail.

- Let a port after a comma inherit the range before it.

- Count a port range width in either order.

- Keep reading the top body across a commented endmodule.

- Say declared rather than injected for an LLVM pair control.

- Name the stage that a pair replay timeout or storage limit stopped.

- Name the failing stage and error line when a pair module does not build.

- Name the boundary sample count in an LLVM pair agreement.

- Say that a boundary agreement does not establish an LLVM refinement.

- Refuse a repeated shared parameter name.

- Reuse the recorded parameters when a run replays.

- Send a shared RTL parameter to Icarus and Yosys in the equivalence lane.

- Name the reasons that a refused baseline record earned.

- Guard every equivalence stage marker with a fixture run.

- Refuse a candidate closure that repeats an earlier candidate.

- Name the build stage apart from the simulation stage.

- Name all five synthesis stages in the validation guide.

- Refuse a synthesis comparison whose candidate bundle is the baseline bundle.

- Refuse a candidate closure that matches the reference bytes.

- Read the interface stage from the top module body alone.

- Read the interface stage from ANSI headers and separate port declarations alike.

- Name every receipt claim that falls outside the hardware contract.

- Bind the compared reference source into the synthesis comparability key.

- Admit imported lifecycle traces before any model case, so a refusal never waits behind model work.
- Give the documented fixnum control an explicit deadline that a real Chicken compile fits.

- Share the 64-bit interface stage between RTL admission and synthesis.

- Refuse a candidate whose top-module ports differ from the frozen 64-bit interface.

- Make a retained protocol counterexample read as JSON, and mark its normalization.

- Publish the hardware fixture verdicts in one inventory, and test them against the directory.

- Refuse a synthesis bundle whose separate request record drifts from its report.

- Keep an engine error, an incomplete candidate closure, and a checked defect distinct in synthesis.

- Report another Yosys failure as a harness error, and refuse a malformed shared parameter.

- Test that the command selection table names every validation subcommand.

- Keep a replay timeout and a storage stop distinct from an LLVM pair agreement.

- Label an injected LLVM pair control apart from a discovered defect, and refuse another convention or attribute.

- Replay a retained LLVM IR pair from its copied modules, and state the obligation in words.

- Replay an admitted LLVM IR pair over sixteen boundary inputs, and report a disagreement with its witness.

- Admit caller-supplied LLVM IR pairs under one versioned relation, and refuse unsupported bodies at once.

- Admit a sparse switch that lowers to an equality chain, and prove its exact module theorem.
- Add a switch case-generation profile, and prove one generated switch case end to end.
- Publish the retained Wasm proof verdicts in one inventory, and test them against the admission.
- Refuse a dense switch, a case with two branch or switch steps, and a loop step before the proof starts.
- Compare admitted synthesis measurements under one frozen comparability key.
- Refuse a percentage claim when the cell model, target, stage, or contract changes.
- Keep generic counts apart from mapped site use, timing, and power.
- Keep every dominated synthesis attempt inspectable, and rank only admitted records.
- Track the program locations that generated-program inputs actually execute.
- Search for input witnesses under one explicit deterministic budget.
- Minimize the witness suite, and keep an unresolved location unresolved.
- Retain semantic targets in guided campaigns, separately from region entries.
- Record the semantic policy, budget, seed, and retention value in each campaign.
- Replay one retained semantic search and refuse a changed program or witness.
- Synthesize admitted combinational RTL with a pinned generic Yosys flow.
- Simulate the retained netlist and prove it equivalent to the admitted RTL.
- Record generic cell and wire counts, and keep timing and power unsupported.
- Replay the synthesis flow and record any netlist digest variation.
- Admit a witnessed RTL simulator relation as a reduction target.
- Name one divergent backend only when two simulators agree with the model.
- Keep a family disagreement unattributed, and retain the exact candidate module.
- Parse each oracle-matrix contract instead of its first textual name match.
- Record the contract extraction identity, and refuse an unknown identity on replay.
- Reduce C++ wrong results only with one agreeing non-optimized driver reference.
- Export a standalone C-family reproduction with the exact compile and run command.
- Keep an exported C-family reproduction unverified when a fresh run misses the wrong result.
- Admit external combinational RTL only after simulation and all-input Yosys equivalence.
- Bind source closures, modules, and parameters to a refused stale digest.
- Replay a retained combinational request from its copied source closure.

- Measure native candidate kernel batches separately from process wall time.
- Reject missing, forged, or inconsistent benchmark telemetry.
- Add an opt-in mnemonic assembly target to dataset export.
- Admit that target only when reassembly reproduces the exact finalized bytes.
- Generate bounded-buffer cases with valid load and store boundaries.
- Mutate buffer contents, lengths, and memory operations within case bounds.
- Record the versioned generation profile in campaign and guided settings.
- Admit a custom Zig executable for enabled C and C++ compiler matrices.
- Keep the Zig cc and c++ subcommands with the selected executable path.
- Reject an explicitly supplied tool option when its lane does not use it.
- Accept explicit default tool values only for their consumers.
- Give each Verilator optimization mode its own build directory and executable.
- Reject a zero-exit Verilator build that does not produce the current executable.
- Accept bounded ready/valid and FIFO transition contracts with a formal harness.
- Check each safety property and required cover at a declared bound.
- Keep a bounded pass separate from an unbounded or induction claim.
- Refuse a changed contract, harness, RTL, or solver identity on replay.
- Accept versioned hardware contracts with frozen manifest bindings.
- Bind the complete required assertion collection in canonical identity order.
- Declare a frozen expected-inventory strategy, partition set, and property map.
- Admit no hardware evidence with a missing, repeated, or substituted result.
- Keep a completion marker or optional result outside the expected inventory.
- Require each hardware coverage entry to state its frozen assertion statement.
- Version the hardware binding and reject a receipt from an earlier version.
- Separate hardware inspection from evidence admission.
- Reject historical or unattested device evidence.
- Add the independent hardware consumer and its fixtures.
- Retain versioned failure signatures and finer subgroups.
- Normalize only the panic thread identifier in a diagnostic identity.
- Retain mismatch input and buffer output witnesses.
- Keep the broad failure category for compatible reports.
- Publish the versioned capability matrix.
- Check the capability inventory against lane, benchmark, and profile dispatch.
- Document the capability matrix and its consumer.
- Guard the source corpus manifest rules.
- Guard the absent Kani archive rule.
- Name the corpus manifest remedy for an unknown fixture.
- Name the Verus case on an absent input.
- Document the absent regression predicate rule.
- Guard the absent revision sequence rule.
- Name the regression predicate on a malformed input.
- Name the revision sequence on a malformed input.
- Name a repair trace that is not a file.
- Name a lifecycle trace that is not a file.
- Show the trace report on a failed assertion.
- Correct the absent proof exit code.
- Reject a dataset case directory.
- Name the Verus case file on a malformed input.
- Free the validation tests from low disk space.
- Free the oversized trace test from disk pressure.
- Name the supplied proof file on a malformed input.
- Name the dataset case file on a malformed input.
- Guard the baseline file rule.
- Reject a source manifest directory.
- Reject misplaced language tools in the benchmark.
- Reject lane-scoped benchmark options outside their lanes.
- Reject the CHICKEN fault control outside its lane.
- Test the C matrix drivers.
- Test the C++ matrix drivers.
- Keep the source byte default assertion current.
- Document the source size bound.
- Document the campaign trial rule.
- Document the reduce evaluation bound.
- Document the dataset budget bounds.
- Document the candidate option bounds.
- Name a file output parent in the directory error.
- Name a file output path in the directory error.
- Reject a bundle entry that is a directory.
- Reject a manifest directory in the coverage and guided commands.
- Name an absent manifest path in the coverage and guided errors.
- Test the self-test case bound.
- Document the storage limit bounds.
- Document the cache size bound.
- Document the guided reduction bound.
- Document the benchmark warm-up bound.
- Document the benchmark sample bounds.
- State the lane rejection rule in the option reference.
- Link the spacewasm revision in both guides.
- Link the Bend guide revision to its package.
- Link the spacewasm guide revision to the code.
- Fold the duplicate storage stop test.
- Reject a Rust toolchain outside the Rust lane.
- Reject the C family tool paths outside their lanes.
- Reject the remaining tool paths outside their lanes.
- Give the C++ failure test a longer deadline.
- Reject each language compiler outside its lane.
- Let the Kotlin lane select its Java runtime.
- Reject Java tool paths outside the Java lane.
- Reject a Go compiler outside the Go lane.
- Reject a Bend frontend path outside the Bend lane.
- Test the Verilog lane backend names.
- Test the Lean lane backend names.
- Name the Rocq lane backends in the guide.
- Name the F* lane backends in the guide.
- Name the Bend lane backends in the guide.
- Test the JavaScript execution lane.
- Test the Haskell lane modes.
- Test the Kotlin lane modes.
- Test the Swift lane modes.
- Test the OCaml lane rules.
- Test the Java lane executions.
- Give the extraction failure test a longer deadline.
- Test the Go lane builds.
- Test the native lane candidates.
- Test the documented C compiler default.
- Test that a passing trial has no failure.
- Test the six-digit source trial directories.
- Test the source mutation defaults.
- Document the replay link rule.
- Name the corpus manifest link and its remedy.
- Name the file when a corpus manifest does not decode.
- Name the build source link in its error.
- Name the source trial link and its remedy.
- Name the file when a source trial does not decode.
- Name the retained case when it does not decode.
- Document the output-inside-bundle rule.
- Name the file when a translation case does not decode.
- Test the validation command table.
- Say that a directory Verus binary is not a file.
- Say that a directory proof case is not a file.
- Reject a directory MIR source as not a file.
- Name the generated Aeneas model read.
- Name the checker derivation decode.
- Name the file when a native comparison input does not decode.
- Name the worker case file when it does not decode.
- Name the file when a reduction report does not decode.
- Name the file when a replay case does not decode.
- Name the file when a failure record does not decode.
- Test the guided storage stop numbers.
- Test the failed worker note.
- Test the unsupported reduction report.
- Keep the absent bundle file check in one test.
- Fold the duplicate timeout test into the bundle test.
- Test the generated bundle timeout.
- Name the pipeline error list.
- Test the missing pipeline binary rule.
- Reject an absent repair trace with its path.
- Reject an absent lifecycle trace with its path.
- Document the absent cache trace rule.
- Test the absent WasmCert closure report.
- Reject an absent cache trace with its path.
- Name the source-fuzz storage options.
- Name both needs for repeated Wasm calls.
- Test the concurrent actor and key ranges.
- Pin the Wasm candidate phases.
- Scope the measured lane count in the benchmark guide.
- Correct the benchmark distribution count.
- Test the comparison row fields.
- Test the revisions cache evidence.
- Test the documented trace bounds.
- Place the four model fields beside the cache protocol.
- Document the daemon tool directory default.
- Document the unverified regression record.
- Remove the lane condition from the Rocq driver row.
- Test the failure group digest key.
- Reject a cg-gcc selection without its three paths.
- Name the default fixtures in the help text.
- Name the default conformance fixtures.
- Name the documentation check in the development table.
- Name every step in the release check list.
- Limit the install_name_tool symptom to the chicken lane.
- Document the coverage export shape.
- Name the Verilator make remedy in the guide.
- Test the Rust observation phase and build record.
- Match the output remedy to the command reference.
- Generalize the tools command help text.
- Name the chicken lane in the install_name_tool row.
- Test the datalog lane backends.
- Place trial removal state in the guided results.
- Name the cache path when its setup fails.
- Test the documented cache size bound.
- Test the guided cache option split.
- Test the checker table case counts.
- Test the both lane candidates.
- Explain an unused compiler option in the guide.
- Hold a load-tolerant timeout in three lane tests.
- Name the file in a proof decode failure.
- Name the proof evidence file in the raced size stop.
- Check the baseline length before the read.
- Hold the oversized baseline with a sparse file.
- Name the oversized baseline file.
- Name the unsupported baseline schema file.
- Test the incompatible baseline detail.
- Document the tool entry for a non-regular path.
- Test the missing PATH tool remedy.
- Test a directory tool path.
- Name a tool path that is not a regular file.
- Test the failed version probe entry.
- Test the requested tool path in the report.
- Name the bad checkout path in the tools report.
- Name Aeneas in the probed tool list and test the set.
- Test the existing output directory remedy.
- Name an output directory that already exists.
- Name the Verus root option in the guide and test it.
- Test the missing tool report entry.
- Correct the corpus manifest rule and test it.
- Test the absent Vermilion root rule.
- Name the symbolic link in a refused MIR input path.
- Allow a symbolic link directory in an input path.
- Correct the absent candidate input rule and test it.
- Cover native-candidate in the storage option split test.
- Name the free value in the storage troubleshooting row.
- Test that a timed-out report names the stopped case.
- Hold a low free-space floor in two evidence tests.
- Test the storage stop text.
- Name the free and minimum free bytes in a storage stop.
- Test the absent replay bundle invalid argument.
- Name the replay tools file in the workflow guide.
- Qualify lane outputs in the bundle table and test its files.
- Test the saved bundle lane and timeout.
- Test the documented benchmark starting sizes and seeds.
- Test the documented benchmark defaults.
- Harden two observer test deadlines against parallel load.
- Test the absent MIR source invalid argument.
- Name a native cache-protocol actor that cannot start.
- Name the remedy for a command that cannot start.
- Keep the source and platform probes on PATH.
- Probe the macOS CPU identity at its fixed location.
- Document and test the comparison workload statuses.
- Name the stopped cache-protocol case in its report detail.
- Name the absent flag probe in a failed MIR report.
- Test the documented input pair count.
- Test the outcome mapping for an absent wrapped input.
- Check the lane table rows against the accepted lanes.
- Test that the lane table names every accepted lane.
- Test the documented campaign defaults.
- Test the documented storage defaults.
- Test the documented timeout defaults.
- Name the absent digest input path.
- Name the coverage JSON and Cargo metadata paths.
- Name three build identity input paths.
- Name absent Kani evidence and probe target paths.
- Name absent memory and Terrane evidence paths.
- Name absent WASM and RISC-V proof evidence paths.
- Name the absent proof evidence path in the assembly proof lane.
- Add the timeout hint to the Terrane runtime stop.
- Warn about the short Terrane default timeout.
- Name the comparison directory inputs.
- Split the absent tool detail into a path case and a PATH case.
- Name the PATH search in an absent tool message.
- Document the isolation report fields.
- Document the cache protocol report fields.
- Correct the native candidate report field names.
- Document the dataset report fields.
- Name the held-out scored input path.
- Name the ShellCheck step in the workflow lint.
- Document the unsupported reduction message.
- Name the regression report fields.
- Name the passing trial field.
- Remove a duplicated supplement sentence.
- Name the generated bundle files.
- Complete the replay bundle file table.
- Document the copied cache build record.
- Name the zero JavaScript compilation interval.
- Name the frontend observation phases.
- Name the lanes affected by the Darwin shim symptom.
- Test the Prolog lane tools.
- Align the bare run configuration default with the run default.
- Save the run timeout default in a generated bundle.
- Correct the matrix fixture default and its unavailable summary rule.
- Test the conformance fixture default.
- Correct the snapshot report field name.
- Correct the default conformance fixture count.
- Name non-regular evidence artifact paths.
- Name more non-regular input paths.
- Name non-regular input paths in three checks.
- Name a non-regular revision sequence path.
- Give Rust test builds a load-tolerant default process timeout.
- Test the build-system adapter set.
- Remove a duplicated source default sentence.
- Test the dataset optimization argument rule.
- Name the absent native candidate input path.
- Document the comparison row keys.
- Document the coverage storage keys.
- Document the smoke check command.
- Document the absent self-test toolchain result.
- Reject an unknown dataset optimization mode as an argument error.
- Test the Wasm lane candidate set.
- Document the determinism difference keys.
- Test the self test storage stop note.
- Document the iteration default.
- Document the corpus report fields.
- Name the absent standalone regression source path.
- Report an absent verus-artifact root as unavailable.
- Take the build-system report outcome from its adapters.
- Name the first failing RISC-V artifact in the report detail.
- Name the absent fixed repair manifest path.
- Name the absent Kani release archive path.
- Test the dataset case path error.
- Name the incompatible baseline reasons in the report detail.
- Test the compiler matrix lane rule.
- Name the probe status when benchmark metadata fails.
- Check benchmark storage before the git probes.
- Document that a lane ignores compiler options for other languages.
- Reject the compiler matrix on a lane without C or C++.
- Test the Bend lane candidate set.
- Document the stable snapshot capture detail.
- Keep the docs contract tests independent of free disk space.
- Add the free space symptom to the setup table.
- Record the coverage storage stop counts in storage.json.
- Document the self test storage stop note.
- Test the generated bundle file set.
- Document the generated bundle file set.
- Document the native candidate input rule.
- Document the benchmark component cache state.
- Document the benchmark row fields.
- Name the guided replay report path in its error.
- Name the missing bundle files when reduction cannot start.
- Name the missing bundle files when replay cannot start.
- Document the daemon mode O2 and unwind limit.
- Document the conformance fixture default.
- Document the coverage summary keys.
- Name each failing Terrane stage in the report detail.
- Document that the TinyCC driver runs at O0 only.
- Document the pipeline outcome for missing tools.
- Reword the MIR input message to name the path.
- Document the unavailable cg-gcc prerequisite outcome.
- Document the unavailable verdicts outcome for an absent root.
- Name the path when an explicit frontend binary is absent.
- Document the scored learner file mode.
- Name the path when a translation case file is unreadable.
- Name the path when a dataset case file is unreadable.
- Name the path when a revision sequence is absent.
- Add the Darwin linker tool symptom to the setup table.
- Skip the fixnum control when the host linker tool is unusable.
- Add the lane-tool `PATH` symptom to the setup table.
- Test the unavailable outcome for a missing debugger.
- Report an unusable debugger as `unavailable` with the probe detail.
- Reject SSH mode without an isolated and safe endpoint.
- Reject emulator runner arguments without exactly one `{binary}` placeholder.
- State what the four Lean backends report without their setup.
- State the build-system source default.
- Reject an absent MIR source before the check runs.
- Test the documented fields of a guided storage stop.
- Describe the failure-group key as a sixteen-character digest.
- State the exit code for an incompatible benchmark baseline.
- Test the file hash against a published BLAKE3 digest.
- Test that a recorded command archive is readable by its label.
- Record statement-audit evidence paths from the command archive that the session wrote.
- Test every documented campaign field against a real Clif campaign.
- Name the path when an oracle-matrix replay artifact is absent.
- Lint every workflow with the documented actionlint command.
- Name the before and after Verus binary when Verus churn capture is unavailable.
- Name the before and after Charon binary when churn capture is unavailable.
- Test the 64 KiB trace bound on the lifecycle check.
- List the Rocq extraction script in the replay bundle table.
- Test the documented split between guarded and ordinary storage options.
- State the reduction evaluation default and its accepted range.
- Say that the `gcc` development shell exists only on Linux hosts.
- Test the documented input count of a generated case.
- Name the baseline report path and its file rule in the benchmark error.
- Name the chosen setup file when the build-system check cannot read it.
- Name the path when a source corpus manifest is absent.
- Name the manifest path when the corpus check cannot read it.
- Reject `--python` outside compiletest conformance mode.
- Name the path when a regression bundle is absent.
- Name the path when a source-fuzz replay bundle is absent.
- Reject an absent candidate case or assembly file before any run.
- Reject an absent case or contract file before any proof run.
- Reject an absent tactic supplement before any candidate or proof run.
- Report `unavailable` when a native candidate replay lacks its proof closure.
- Name the report fields that a native candidate keeps.
- Give the private scored record owner-only permissions, as the guide describes.
- Link the spacewasm module in the source map and test every source directory.
- Test that the source map names every root module.
- List the build-input, case-contract, probe, and docs-contract modules in the source map.
- Define `unsupported` beside the differential observation labels.
- Test that an absent proof closure reports `unavailable` in both proof lanes.
- Keep an `unavailable` record when the provenance checks cannot start a tool.
- Keep an `unavailable` report when the pipeline cannot start the Charon binary.
- Say that the implementation-repair option belongs to the ExVerus program.
- Test the relibc promise that its case, size, and seed defaults match `run`.
- Say what `--check-lifecycle` does for the memory check.
- Test that the CI coverage table names every workflow file.
- Name every workflow that keeps artifacts for fourteen days.
- Name the process deadline that the build matrix passes on hosted stages.
- Name the default generated-model step bound for the RISC-V proof lane.
- Name the default step bound for the Wasm proof lane.
- Name the default proof search limit for the assembly lane.
- Name the exact reduction report fields.
- Name the dataset report kind and schema.
- Name the kind that an ordinary native run report carries.
- Say which drivers the compiler matrix adds to the C and C++ lanes.
- Name the note that an `unverified` observation carries.
- Consolidate the four numeric bound tests into one table with a shared parse helper.
- Test the documented case-count bounds where the count stays affordable.
- Test the documented generated-size bounds at both ends.
- Test the documented seed bounds, including the largest unsigned value.
- Test the documented timeout bounds against the parser.
- Correct the self-test backend sentence, because the option repeats.
- Document `--manifest-path`, the guided cache limits, and `self-test --rust-backend` in the CLI reference.
- Test that every `run` option appears in the CLI reference.
- Test the documented CHICKEN fixnum fault control, which must disagree with the model.
- Raise the tight test deadlines, so a loaded machine cannot report a startup timeout as a missing output line.
- Test the documented failure control, including its replay, from the built CLI.
- Say that `both`, `native`, and `all` select combinations of the README lanes.
- Fail lane tool verification when the script and the manifest declare different binaries.
- Test that the reference Rust backend values match the CLI.
- Test that every flag in the CLI reference exists in the command tree.
- Test that the lane table and the `--lane` values agree in both directions.
- Add the `verilog`, `datalog`, `prolog`, `chicken`, and `lean` lanes to the lane table, which `all` already ran.
- Name the literal default of the build-system source option, and check the other documented defaults.
- Pin the documented source-fuzz defaults to the campaign defaults.
- Say that native target mode needs `--target` set to the host triple.
- Reject target options that the selected mode cannot use, before the run starts.
- Reject an absent `--fetch` or `--proofs-root` before a binary proof run, with exit 2.
- Run the CLI unit suite in the native protocol workflow, with the two instrumented builds skipped.
- Run the extension Python suites in the native protocol workflow.
- Run every Python test file in `lab:check`, which no gate covered before.
- Record the store name when a lane tool probe prints no digit, so version drift stays detectable.
- Test that the repair acceptance table lists all six checked properties.
- Test the shared case-count default that the CLI reference promises.
- Add a docs contract test for the storage defaults, which covers six commands.
- Remove the Verus stage list that the new table repeats.
- List the Verus VIR stages that snapshots and provenance accept.
- Name the two cost advisor statuses and the crossover record.
- Show how to lint a workflow edit with actionlint, and record that both workflows pass.
- Stop a changelog-only edit from starting the documentation job.
- List the case observation phases, and name the exact meaning of the `artifact` and `launch` phases.
- Say what a storage stop reports in its message.
- Say that CI builds the package and runs its sandbox tests.
- Build the native package in CI, so the sandbox library tests run there.
- Say where a fuzz campaign writes each trial.
- Point the regression example at the `trials/` directory that a fuzz campaign writes.
- List every command that accepts storage limits, including `benchmark`, `dataset`, and `native-candidate`.
- Read the CLI reference once in each contract test.
- Name the `trials/` directory in the guided output table.
- Say that a failed Clif or Wasm worker names its reason in the note.
- Run the CLI contract tests when only documentation changes.
- Name the reference rows that the test needs instead of counting length.
- Say that Clif candidates run only after a reference produces values.
- Say that the documentation job needs no Nix shell.
- Run the documentation checks on documentation changes. No workflow covered `docs/`.
- Reject a missing or malformed case count before a lane rerun starts.
- Assert that a failed campaign observation records its reason.
- Name the worker failure reason when a Clif or Wasm worker exits nonzero.
- Test the four documented campaign counts by name, so a rename fails.
- Say that the combined release check also validates documentation links.
- Cover nested Nix packages in the local format check, not only the top glob.
- Fail the include scan test when it sees no crate assets.
- Fail the timeout table test when a command row goes missing.
- Test the Wasm invocation cycle rule directly, beside the CLI rejection.
- Reject Wasm invocation counts that do not divide the case input pairs, as the docs promise.
- Say which interval holds component latency in benchmark rows.
- Name the `work/` directory that a reduction output also holds.
- Say that `config.json` records Rust candidates in its `daemons` array.
- Describe the empty `tools.json` record that a lane without external tools writes.
- Name the revision report schema instead of an inline number.
- List every file that a failure bundle holds, including the proof-lane sources and drivers.
- State the nightly requirement before the snapshot capture examples.
- Name the command that owns the build cache options in the coverage docs.
- Hold the dated nightly in one constant, and reuse the pinned Lean toolchain constant.
- Compare the documented timeout defaults with each command in a test.
- Document the Lean tool options that the CLI reference table omitted.
- Compare the documented option defaults with the parsed `run` command in a test.
- Fail a test when an `include_str!` asset lies outside the build-input copy set.
- Hold the pinned Rust release in one constant, and fail a test when `rust-toolchain.toml` diverges.
- Parse every documented shell block in the docs check, so a stale command fails the build.
- Vendor the upstream Verus expression, so `nix flake check --no-build` needs no realized store path.
- Copy build inputs through one helper, so a new `include_str!` asset reaches every fixture.
- Make the two instrumented-build cache tests compile again: their fixture lacked the `include_str!` assets.
- Make `self-test` compile its probe again: the snapshot lacked every `include_str!` asset.
- Skip debug info in probe builds, so the default storage limit admits the crate.
- Give the development shell a home directory and a Go build cache, so the Go lane compiles there.
- Make the coverage parity check instrument `cranelift-frontend`, which its own assertion needs.
- Run the library tests inside the Nix package, which needs no external compiler.
- Pin every lane tool as a GC root, and rerun the lanes and the boundary suite from the pins.
- Build the Nix package again: its source set lacked six files that `include_str!` needs.
- Add the CHICKEN Scheme differential lane with `csi`, `csc -O0` and `csc -O3`, plus a `-fixnum-arithmetic` fault control.
- Add the Prolog differential lane with SWI-Prolog, Scryer Prolog and Trealla over one generated program.

- Prove a concrete buffer witness for the alignment and disjointness premises.
- Reject a contradictory buffer witness and a claim that is one byte short.
- Record the spacewasm interpreter lane and its fresh campaign evidence.
- Record the Aeneas Rust-to-Lean stage and its fresh pipeline evidence.
- Compare the pinned Lean version in the Lean lane version gate, and record the lane evidence.
- Gate Lean acceptance on the official export replay and Nanoda, and record each lane pin.
- Record the fresh LLVM translation-validation phase-one evidence.
- Record the multiway switch shape corpus and its lane coverage.
- Record the jump-table refusal and admission-control evidence.
- Add the Verilog differential lane with Icarus and Verilator backends.
- Add the Datalog lane on Souffle with an interpreted and a compiled mode, and refuse a 32-bit engine.
- Cross-check the three finite protocol models with Veil 2.0, and match their state counts.

- Define C and C++ wrapping arithmetic, masked shifts, signed ordering, and arithmetic right shift with portable unsigned helpers.
- Add C++, Zig 0.14, Go, Java, OCaml, Haskell, and JavaScript comparison lanes with retained sources and tool selections.
- Add Rust, C, C++, and Zig selection through `native`. Extend `all` to every compiler and runtime lane.
- Preserve compiler versions, executable identities, source hashes, build output, execution output, and exact mismatch indices.
- Report a RISC-V capture outside the retained 52-byte scalar claim as unsupported, with both lengths named.
- Prove a closed HOL `lab_spec` value per stored input through the retained equivalence, and reject a differing sample by input index.
- Add parsed containment tactics and an external supplement path for native candidates. Reject extra axioms, changed claims, and changed specifications.

- Add C-family compiler matrices for Clang, GCC, TinyCC, and Zig drivers in campaigns, replay, and benchmarks.
- Supply the language tools through Nix. Add native CI controls and full integer, branch, and loop boundary suites.
- Reject successful compiler invocations without an eligible current artifact. Cover repeated optimization modes and byte-identical valid builds.
- Reject build outputs with an incomplete ELF or Mach-O header, even when the executable bit is set.
- Preserve missing tools, compiler failures, execution failures, timeouts, and invalid output as distinct observations.
- Accept Linux ARM CPU identification fields in benchmark metadata when the kernel omits a model name.
- Supply the Linux Swift dispatch library through the pinned shell runtime path.

- Define a bounded external CLI and report compatibility profile with explicit replay configuration schema 1.
- Reject unsupported configuration schemas. Preserve lossless unsigned 64-bit reports and family-specific proof boundaries.
- Add a standard-library Python consumer with real CLIF, unavailable-tool, replay, and benchmark smoke paths.
- Add consumer controls for partial reports, missing evidence, unsupported schemas, and values above JavaScript's exact-number limit.

- Export separate public feedback and private score inputs with independent entropy, fixed budgets, and stable identities.
- Add feedback-only candidate checks, final-only scoring, retained submissions, and model-free replay.
- Keep first-attempt outcomes, feedback calls, private-set scores, and optional artifact-proof admission separate.

- Add a pinned spacewasm interpreter strategy for exact emitted Core Wasm bytes.
- Record engine identities and interpreter categories. Reject fuel exhaustion, traps, invalid modules, and wrong result types without another engine.
- Keep missing interpreter features explicit. Preserve the Rust allocator and serial access to the interpreter allocator interface.

- Add bounded multiway switches across compiler, interpreter, and extraction lanes.
- Credit Xoranth's switch examples and retain fixed dense, sparse, repeated-target, and word-boundary cases.
- Preserve exact 64-bit selectors in Wasm before `br_table` index conversion.
- Add switch generation, mutation, replay, and reduction support.
- Extend guided coverage to frontend switch construction and native table emission. Use schema 5 and map/hit format 04.
- Report named jump-table decoder limits. Preserve exact model, encoding, mode, and artifact identities without dispatch proof claims.
- Extend the dispatch model source review without local ISA rules or new proof claims.
- Find scaled-UXTW signed-load definitions in the pinned Sail source. Keep the HOL Light connection unproved.
- Record the HOL4 ARM8 article-export boundary separately from source instruction support and the unproved HOL Light contract connection.
- Import three original HOL4 ARM8 decode theorems through the unchanged HOL Light reader. Discharge every dependency without new axioms. Keep artifact acceptance separate.
- Check conditional ARM8 instruction execution through the unchanged HOL Light kernel. Preserve explicit premises and keep artifact correspondence unproved.
- Compose four original ARM8 steps and import both conditional dispatch theorems. Keep whole-function artifact acceptance separate.
- Check all nine retained table entries and concrete dispatch targets in the independent HOL Light kernel. Preserve whole-function proof limits.
- Prove native ARM8 prefix exits and complete prefix and dispatch composition. Keep independent prefix and whole-function proof limits explicit.
- Recognize wrapped OCaml failure diagnostics in proof controls. Reject incomplete exception values and unrelated marker text as rejection evidence.

- Add loop-free LLVM refinement checks for rustc and C, with exact IR, tool identities, and native counterexample replay.
- Preserve bounded loop results, solver timeouts, and absent Trivet loop proofs as non-proofs.
- Record LLVM loop-model interface limits, including continuation laws, missing operations, poison, and phi transfer. An existing theorem is not a prerequisite.
- Identify the versioned Trivet archive as paper source only. Keep the missing executable loop model explicit.
- Preserve exact Galois continuation probes, axiom-free arithmetic bounds, and the recursive monotonicity failure without an LLVM refinement claim.
- Record the generic region interface separately from the absent LLVM memory, vector, intrinsic, and branch-poison definitions for captured loops.
- Port the actual Galois evaluator and preserve historical arithmetic. Retain independently checked diagnostics without loop-refinement acceptance.
- Record the actual sequential phi-transfer discrepancy against valid LLVM IR. Preserve conditional proof premises and unchanged evaluator definitions.
- Execute the captured C loop through public Vellvm semantics. Record checked Rocq block equations without Lean admission or loop-refinement claims.
- Measure MPS weight-loader cost and preserve the slower mapping result. Keep runtime behavior and frozen generation limits unchanged.
- Add the exact MPS safetensors pread path. Preserve model arithmetic and frozen limits. Retain completed generation and the unchanged assembly rejection.
- Check captured-function refinement between public infinite-pointer and finite-pointer Vellvm evaluators. Preserve UB, OOM, numeric-proof, optimizer-refinement, and Lean-admission limits.
- Match the public FP32 logit-softcap arithmetic in the bounded trainer. Retain strict reference checks and the separate held-out assembly failure.
- Certify twenty public evaluator Tau steps with a plugin-free kernel check. Retain the next single-transition memory stop and unproved numeric result.
- Import twenty original ARM8 prefix dependency packets without new axioms. Preserve the open conditional stack-write proof and artifact limits.
- Close the conditional ARM8 stack-update proof and import twenty-five prefix dependency packets. Preserve the next bound-proof memory stop and artifact limits.
- Record exact UDIV exports and stock-reader refusals. Select the owner-authorized s2n PR head without changes to the artifact claim.
- Prove the `none` UDIV loop with universal inputs and two fresh kernels. Preserve every rejection control and the artifact claim.
- Check invariant loops and both memory-bound counterexamples under the selected model. Preserve explicit jump-table decoder refusals.
- Complete all 42 selected-model fixture and mode slots with two fresh kernels and 32 rejected controls per slot. Preserve interrupted command records.

- Define fixed HOL case semantics and universal specification equalities, with retained evaluator sample checks.
- Register upstream integer conversions for finite HOL checks. Add signed comparison boundary evidence without changes to case semantics.
- Check universal specification equalities before machine decoding. Preserve specification evidence separately from unsupported artifact results.
- Add invariant loop proofs, case contracts, bounded external tactic plans, and complete proof replay identities.
- Stop composed-loop proofs at open invariant obligations. Count a wrong-invariant rejection only after an audited kernel refutation and a non-refutable control.
- Prove the 24-loop fixture beyond the default machine bound. Keep proof fuel at 4096 and preserve separate admission and replay evidence.
- Add fixed buffer arguments across comparison lanes. Extend artifact theorems to output contents and memory-access bounds.
- Exclude output-buffer reads from artifact memory claims. Retain a proof-enabled native regression for matching values with an invalid read footprint.
- Prove both out-of-bounds buffer controls in the pinned kernel. Retain exact counterexample statements and concrete call-condition proofs in the native smoke.
- Extend bounded Kani checks to switches and buffers without larger production instruction or loop limits.

- Add Linux x86-64 artifact capture with System V ABI proofs and explicit unsupported instruction results.
- Restrict x86 loop-count splits to decoded control flow. Preserve concrete wrong-result rejection for loop source cases.
- Add exact Core Wasm proofs through WasmCert. Retain logical axioms, opaque SIMD parameters, and unsupported instruction controls.
- Use the fully pinned current Sail ArchSem V2 model for RISC-V scalar proofs. Bind exact bytes and specifications to fresh independent kernel checks.
- Remove the default historical Basis setup route. Retain its original evidence without a model-equivalence claim.
- Connect Verus source checks to rustc object bytes and HOL artifact proofs. Keep the general semantic link reviewed, not proved.

- Add Aeneas translation from the shared LLBC input, with concrete Lean comparison and independent proof checks.
- Add a Lean lane with separate kernel, interpreter, and native O0/O2 results.
- Gate proof acceptance on fresh official Lean and Nanoda checks, axiom checks, and invalid controls.
- Add a pinned Lean 4.29 exporter profile for the current Sail model.

- Add canonical teacher dataset export with structural splits and prompts without checker-only inputs or teacher assembly.
- Execute external native candidates only inside the selected security boundary. Retain exact bytes, ABI checks, output words, and proof replay.

- Add pinned Bend 2.0.39 extraction with two-`U32` arithmetic, bounded loops, exact decimal output, and generated-C O0/O2 comparisons.
- Keep frontend checks, extraction, and native execution separate. Preserve generated C and reject frontend-only success.

- Add Rocq extraction with normalized 64-bit integers, checked branches and loops, and native OCaml comparisons with Zarith.
- Supply Stdlib and Zarith through Nix. Preserve source checks, extraction, native output, source identities, and missing-tool outcomes.

- Add F* extraction with fixed-width operations, checked shift bounds, total step functions, and recursive loop termination measures.
- Compare extracted OCaml through the F* runtime. Preserve verification, extraction, native output, runtime identities, and separate failure outcomes.

- Add paired observer controls with equivalent private states, stable query identities, native semantic checks, retained replay, and explicit counter completeness.
- Separate work regressions from semantic and timing results. Keep native observer counters unavailable without a documented adapter.

- Add scalar determinism contracts with independent references, explicit Rust/C/Go sources, boundary inputs, retained evidence, isolated repetition, and a shift fault control.
- Preserve storage counts when a compiler removes temporary files during collection. Keep vanished build files separate from unavailable tools.

- Add repeated Wasm invocation measurements with explicit module, engine, and instance lifetimes.
- Add an external cost advisor with raw sample ranges, exact identity checks, measured model controls, and explicit absent recommendations.
- Add frozen specification-change audits with immutable references, native source checks, two proof directions, and separate semantic-change review.

- Add a pinned ccache fault and recovery extension with real publication failures, process interruption, private-state cancellation, and fresh-build comparisons.
- Match publication faults through the actual result header. Support libc rename and Darwin libc++ filesystem rename.
- Restrict cache-recovery child environments to the command path and owned settings. Exclude inherited credentials from new process evidence.

- Add optional native Linux relibc validation with host-libc references, generated integer cases, concrete C-library probes, and exact rejection controls.
- Add a pinned static relibc sysroot with allocator and Rust identities, source hashes, generated headers, startup objects, and license notices.
- Pin Cargo source acquisition for relibc and Rust library dependencies. Build the static sysroot offline with the upstream lockfile.
- Retain sysroot identity checks, header dependencies, static ELF admission, link maps, binary hashes, process limits, and lifecycle evidence.

- Add Swift and Kotlin/JVM compiler lanes with exact 64-bit integer semantics, optimization comparisons, replay bundles, and benchmark measurements.
- Preserve generated Swift and Kotlin sources and compiler selections in reports and bundles.
- Supply Swift, Kotlin, and a JDK through the pinned development shells. Add native integer, branch, and loop boundary regressions.

- Add repeatable success and unavailable-compiler walkthroughs with unique output directories, expected exit codes, preserved failure bundles, and replay examples.
- Add task-based topic guides for setup, architecture, CI, workflows, coverage, benchmarks, validation, and proof tools.
- Document report fields, outcome semantics, failure diagnosis, replay inputs, and safe evidence distribution.
- Add a public CLI reference for option defaults, accepted ranges, output paths, nested commands, and replay constraints.
- Document exact unsigned 64-bit JSON values and JavaScript number precision limits.
- Add contribution and handoff guides with package checks, source and binary records, license requirements, and explicit verification limits.
- Correct source-fuzz common-option placement and select the pinned nightly for the Wasm target example.
- Remove local-only run links and historical result tables from the current reference.
- Document C11 signed-conversion and right-shift assumptions without a universal C portability claim.
- Add MIT and Apache-2.0 license texts with the approved compiler-lab contributors attribution.
- Preserve canonical legal wording with named, file-local STE exceptions.
- Include both license files in Nix source inputs and installed package notices.

- Add optional build-system validation for Mantle, Crane, crate2nix, naersk, Nixpkgs, Buck2, and Bazel.
- Compare independent Cargo references, fresh and retained products, compiler-lab self-probes, and bounded failure controls.
- Separate dependency acquisition from offline validation. Preserve native reports, generated inputs, source identities, product evidence, and private CI report assets.
- Bind private Mantle Cargo inputs to exact revisions and NAR hashes through setup-local transport. Preserve canonical Cargo lockfiles.
- Remove host-speed assumptions from process integration checks. Retain process status, diagnostics, and descendant checks.
- Keep crate2nix fixture paths stable across separate test derivations. Check path rejection without an installed sandbox.
- Accept valid Bazel BEP success records that omit numeric zero. Preserve failure and malformed-record rejection.
- Upload private CI evidence in bounded parts. Remove only temporary upload parts after successful transfer.
- Check Buck2 revision, executable-hash, and object-build-ID forms against separate pinned and native identities.
- Run the Python identity regression in the declared optional setup phase. Keep default package test inputs unchanged.
- Declare pinned Clang, LLD, LLVM, and binary utilities for Buck2. Preserve C++ driver invocation names.
- Use a fixed declared Bash and utility runtime for Bazel actions and tests. Reject absent runtime inputs.
- Preserve native build-script link directives in Buck2. Apply the declared PATH to Bazel target and exec actions.
- Declare pinned Git for native workspace tests. Reuse private short socket paths and embedded corpus fixtures under native test runners.
- Run Mantle validation in an owned mapped-user namespace. Retain strict storage accounting and explicit finite storage limits.
- Create Mantle's run-local output stores before native planning. Preserve retained products.
- Add a separate Mantle report-contract profile with complete typed records, preserved strict predicates, and pinned generation inputs.
- Check positive fixtures and focused Nickel rejection controls. Bind runtime report admission to source hashes, raw tool paths, and executable digests.
- Keep owned corpus snapshots writable without changes to original inputs or executable bits. Verify dependency edits from read-only fixtures.
- Preserve complete vendor directories in Mantle archives. Exclude generated state only at the source root.
- Record successful native Linux campaigns for all seven build adapters. Keep remaining Darwin runs explicitly unverified.
- Add optional finalized AArch64 CLIF artifact proofs with pinned HOL Light and s2n ISA tools.
- Bind universal result, termination, ABI, and event-memory claims to exact executable bytes and an independent mathematical case specification.
- Admit proofs only after fresh kernel checks and retained rejection controls. Keep unsupported instructions, incomplete bounds, and resource failures separate from proof acceptance.
- Declare Bash and patch HOL build-script interpreters. Recheck retained AArch64 certificates on Linux without a sandbox bind.
- Normalize multiplication proof expressions with pinned upstream arithmetic and word rules. Preserve original capsules before current-certificate rechecks.
- Record complete artifact-mode results and exact native kernel identities. Preserve unsupported loop decoding as an explicit non-proof.
- Add an optional shadow statement-audit lane with isolated pinned SemantEq, Lean, and Mathlib.
- Bind frozen formal references, generated obligation maps, both proof directions, module identities, axiom audits, and strict configuration.
- Preserve existing repair acceptance. Keep incompatible toolchains and incomplete equivalence results explicit.
- Exercise real logical, integer, protocol, source-replacement, and cancellation controls. Record measured pilot results and automated reference-review limits.
- Add repeatable component and compiler benchmarks with fixed workloads, separate phases, explicit cache states, raw samples, and latency distributions.
- Add compatible-host baseline comparisons and optional benchmark CI with retained reports. Keep unavailable and failed compiler results separate from successful measurements.
- Add an optional Terrane lane with immutable source and tool pins, offline runtime builds, and separate frontend, proof, and runtime outcomes.
- Verify a six-operation arithmetic bridge and local provenance predicates. Admit proofs only with exact function evidence and a named false-claim rejection.
- Compare real Terrane arithmetic with the lab over boundary and seeded operands. Keep excluded operations and evaluator proof bounds unchanged.
- Preserve source archives, hashes, tool identities, Cargo inputs, native results, and MPL-2.0 notices. Keep standalone Wasm migration failures explicit.
- Share one pure evaluator between runtime case execution and Kani proofs. Move `Condition` and `Step` to `compiler_lab::evaluator`.
- Prove scalar operands, branch selection, bounded loops, and composition for programs through four instructions with loop limits through four.
- Prove XOR, AND, and OR against independent per-bit truth tables for unrestricted word inputs.
- Add deterministic operation and instruction models for compositional proofs. Record their dependencies and source hashes.
- Record structural bounds and per-harness unwind bounds in Kani manifest and report schema 2.
- Add concrete counterexample controls for unsigned comparison in a signed branch and omission of the final loop iteration.
- Add scheduled Miri checks on Linux and Darwin with a pinned nightly, prepared sysroot, invalid control, and retained setup evidence.
- Add an optional Kani lane with pinned release archives, verifier identities, and an isolated Rust toolchain.
- Share pure integer helpers between case evaluation and seven symbolic arithmetic, shift, and rotation proofs.
- Retain proof sources, bounds, structured property results, counterexample playback, and artifact hashes.
- Accept a proof only with exact claim evidence and complete safety checks. Keep incomplete, unsupported, and resource-limited results distinct from proofs.
- Check a deliberate false-claim control and an insufficient-unwind control without classifying either as proved.
- Add optional lifecycle trace checks to captured compiler commands without trace allocation on normal calls.
- Bind runtime traces to process results, checker sources, and executable identities. Preserve original process errors and explicit incomplete traces.
- Add bounded concurrent build-cache checks for publication, protected copies, eviction, interruption, and recovery.
- Keep a dependency checkout's Git revision out of the guided source filter. Reject cache reuse for a preserved mapping with a different filter.
- Record a bounded coverage-guided Linux campaign on build-host with fixed seeds, explicit storage limits, and retained evidence.
- Connect checked model schedules to real cache operations through synchronized native actors.
- Separate model replay from native reproduction and retain invalid-model controls with exact artifact identities.
- Remove partial cache copies through anchored file deletion. Preserve existing run artifacts and sealed cache entries.
- Add local protocol tasks and Linux and Darwin CI with larger scheduled bounds and retained failure evidence.
- Add pinned devenv and flake inputs with lock files.
- Share the Rust toolchain and project-local Cargo and Rustup state across both development shells.
- Add the Nix package, app, formatter, unit checks, and installed CLI smoke check.
- Add devenv check and smoke tasks, test commands, and direnv integration.
- Add a self-test command that compiles compiler-lab through its own compiler adapters.
- Compare deterministic probes across rustc optimization levels and selected Rust backends.
- Preserve source snapshots, compiler evidence, and daemon worker logs for self-test runs.
- Separate ra-jit preparation from the verified comparison build.
- Distinguish compiler setup timeouts from unavailable toolchains.
- Add coverage-guided integer campaigns with live LLVM counters and retained replay bundles.
- Change retained cases and preserve parent links and source coverage gains.
- Add bounded failure reduction with strict defect identity and reference checks.
- Reduce supported guided failures automatically without changing the campaign failure result.
- Add isolated nested, thread, and uncaught panic checks to each self-test compiler build.
- Make schema 4 self-test reports include numeric acceptance, panic evidence, storage limits, and cleanup status.
- Stream large LLVM exports to files without the diagnostic pipe limit.
- Add run-size and free-space limits to coverage, guided campaigns, and self-tests.
- Stop child process groups at storage limits without a compiler-defect classification.
- Remove owned temporary profiles and build targets while preserving cases, evidence, and executables.
- Preserve partial results and report storage stops and cleanup failures.
- Record a bounded campaign and retained-case comparisons across Cranelift releases.
- Add cg-clif and cg-gcc Rust candidates with matched LLVM references.
- Pin the nightly, GCC backend, patched libgccjit, and GCC standard library sysroot in Nix.
- Add Core Wasm output and explicit Wasmtime Cranelift and Winch workers.
- Preserve backend, sysroot, compiler, and module identities in command evidence.
- Add wasm and all lanes with replay and reduction support.
- Make schema 3 probes record Wasm results and unsupported panic checks.
- Signal each child process group at most once during timeout or storage cleanup.
- Replace per-case LLVM profile merges and exports with direct worker counters and Rust source-entry evaluation.
- Cache coverage mappings by binary BLAKE3 hash and profile ABI version.
- Use dense region IDs and checksum-protected bitsets for guided case selection.
- Preserve LLVM counter expressions, macro expansions, skipped regions, and generic instantiation counts.
- Keep complete LLVM reports through the coverage command.
- Make schema 4 guided reports preserve feedback evidence, cache provenance, and stage timing.
- Reuse instrumented builds across campaigns with complete input identities, atomic publication, bounded storage, and independent run copies.
- Use BLAKE3 for application identities and retain MD5 for LLVM protocol references.
- Add a C differential lane that compares C at O0 with the integer model and C at O2 with O0.
- Select the C compiler with `--c-compiler` and preserve `case.c` in bundles.
- Keep missing C compilers and C compile failures as observations.
- Add `validate snapshots capture` and `validate snapshots diff` with schema 1 MIR snapshots.
- Compare MIR snapshots by function and ignore const-evaluation duplicates.
- Reject unknown snapshot fields and unsupported snapshot schema versions.
- Add `validate tools` identity probes for Charon, Eurydice, and Scylla binaries.
- Add a Charon LLBC producer to snapshots and a two-binary churn comparison.
- Add a differential Charon and Eurydice pipeline check against rustc at C O0 and O2.
- Keep missing Aeneas toolchain binaries as `unavailable` observations.
- Probe Verus, Vermilion, Lean, Lake, and Z3 identities beside Charon and Eurydice.
- Add a Verus VIR producer with four VIR stages and canonical token diffing.
- Add Verus VIR churn across two pinned binaries.
- Drive Vermilion verdict differentials and `verus-spec-check` instead of a second implementation.
- Add a Verus front-end corpus check with accepted and rejected sources.
- Add per-function VIR and LLBC provenance records.
- Attribute drift to the proof front end, executable front end, or source.
- Record the first changed VIR token and keep absent verdicts explicit.
- Ignore known Verus producer metadata fields in VIR fingerprints.
- Read `verus-spec-check` mutation coverage per function.
- Label changed functions as guarded drift or blind spot.
- Record Lean 4.33, Lake, Mathlib, and the Vermilion differential lane.
- Ask runtime, Verus, and Lean about each mutant that `verus-spec-check` already generates.
- Keep Lean automation gaps as `unknown` rather than as false verdicts.
- Add a second Verus version column and count cross-version verdict splits.
- Run ExVerus as an external proof repair program.
- Recheck every new ExVerus candidate with pinned Verus and Lean.
- Reject a candidate when Lean automation leaves a goal open.
- Freeze caller-owned contracts, specification definitions, assertion contexts, and acceptance harnesses before proof repair.
- Reject executable changes without explicit implementation repair and a frozen harness.
- Isolate proof checks with OS write restrictions, network isolation, and native Verus trust controls.
- Restrict ExVerus writes to results, cache, and isolated temporary storage without project environment changes.
- Audit every generated Lean theorem against the native axiom policy.
- Bind repair claims to exact sources, obligations, tools, libraries, environment, and assumptions.
- Retain runtime clause witnesses and concrete mutant counterexamples with identity-checked replay.
- Separate unresolved proof obligations from runtime counterexamples.
- Reuse upstream sequence facts for shared termination proof support.
- Reuse sequence-prefix and signed-integer lemmas without changes to candidate contracts or executable code.
- Preserve folded spec-function applications and machine clips before bounded proof rewrites.
- Accept the unchanged ExVerus sum-negatives candidate with Verus, Lean, and native assumption audits.
- Add a hash-pinned repair corpus with saved candidates, published references, and contract controls.
- Reuse one isolated acceptance checker for the complete fixed corpus.
- Preserve assertion execution contexts across proof-only loop annotations.
- Reject changed corpus artifact identities before any proof check.
- Support stable, unconditional loop-head reference resolutions without changes to frozen corpus inputs.
- Build the patched adapter inside the isolated checker before artifact identity capture.
- Reuse sequence-update equations in bounded proof search without quantified element-range expansion.
- Accept the unchanged `cell_2_sum` reference with Verus, all 29 Lean obligations, and native assumption audits.
- Pin `cell_2_sum` acceptance as a fixed corpus expectation.
- Bind native or legacy postcondition semantics to caller-owned contract identities without changes to frozen source files.
- Reuse Verus assignment analysis for loop-local reference effects in a private source copy.
- Reuse a three-region sequence reflection theorem for bounded reverse proofs.
- Accept the unchanged Diffy and reverse cases with both provers and native assumption audits.
- Check legacy postcondition semantics and disjoint mutable updates with positive and negative controls.
- Pin frozen array-copy acceptance with both provers and native assumption audits.
- Evaluate Verus integer-bound operators with existing integer literals in the private adapter.
- Record the 64-bit integer-model scope and reject unsupported word-bound architectures.
- Pin frozen array-concatenation acceptance with both provers and native assumption audits.
- Reuse sequence length and index facts to prove a general final-element lemma for `push`.
- Pin frozen append acceptance with both provers, native assumption audits, and a false final-element control.
- Register the existing subrange-extension theorem for sequence proof search.
- Pin frozen array-split acceptance with both provers and native assumption audits.
- Ignore a removed child directory during storage traversal, but retain fatal root and I/O errors.
- Reject missing and replaced storage roots through retained device and inode identities.
- Reuse sequence-prefix and integer-division lemmas for Boolean-guarded vector updates.
- Remove exact duplicate proof assumptions without changes to context caps or proof budgets.
- Pin conditional-average acceptance with both provers, native assumption audits, and a false Boolean-branch control.
- Pin frozen all-elements-equal acceptance with both provers, native assumption audits, and a false early-return control.
- Trace native Lean proof dependencies with per-root axioms, separate type and body edges, and module identities.
- Preserve case-local compiled proof snapshots and bind graph identities to audited source, manifest, extractor, and checker hashes.
- Keep provenance completeness separate from proof acceptance and preserve negative-control outcomes.
- Replace Java/TLC lifecycle checks with pinned Stateright and native Rust models.
- Use Rust child-process fixtures and retain bounded worker execution.
- Record opt-in Rust process events without trace allocation in normal calls.
- Validate observed event order, storage precedence, cleanup, and return through the Rust model.
- Enforce acyclic progress and reproduce saved counterexamples with exact state checks.
- Expose `validate lifecycle` and `checks.<system>.lifecycle` without the old tool flags.
- Retain exact model inputs, native counterexamples, source snapshots, and artifact hashes.
- Reject invalid and incomplete traces and reproduce deliberate model failures from saved inputs.
- Keep finite model checks separate from Rust correctness and existing Verus and Lean proof acceptance.
- Reject unknown fields on payload-free events without changes to their JSON format.
- Move macOS kernel sandbox controls to installed native CLI checks without weaker filesystem or network policies.
- Check positive writes, private temporary paths, and actual TCP access beside permission-error controls.
- Run the installed lifecycle and repair acceptance commands through Nix package checks.
- Model repair acceptance with frozen claims, executable policy, persistent identities, both verifier passes, and native assumption audits.
- Record concrete repair events and check each trace before the acceptance row returns.
- Reject invalid acceptance traces and retain finite-model counterexamples, source snapshots, and artifact hashes.
- Write storage-fixture diagnostics before budget breaches so process termination cannot prevent their emission.
- Model compiler-cache publication and reuse with native Rust and the existing Stateright dependency.
- Bind revision traces to source, dependency, compiler, configuration, output, and daemon epoch identities.
- Compare compiler changes against one retained cache and exercise private daemon restarts.
- Reject stale successful results, failed-build publication, and invalid or incomplete cache traces.
- Preserve immutable output snapshots and replay the finite stale-reuse counterexample.
- Expose `validate cache-protocol` and the installed Nix cache protocol check.
- Replace shell-based descendant termination fixtures with the existing native Rust probes.
- Preserve timeout, storage, output-retention, and delayed-marker checks without shell cancellation races.
- Check a pinned static RISC-V binary through the upstream Rocq and LPS checker and proof controls.
- Reach 191 of 191 verdict parity with 93 of 93 failure spans.
- Add exact LLVM source-entry parity checks for isolated workers and source fixtures on Linux and macOS.
- Add a `validate` command family for compiler state, semantics, diagnostics, memory, and targets.
- Compare ordered source revisions with clean and retained Cargo state and private compiler daemons.
- Emit MIR with `-Zvalidate-mir` and optional optimized execution and debug-assertion compiler checks.
- Execute semantic fixtures or a pinned upstream bootstrap suite through an exact Rust checkout.
- Export and repeat saved failures with exact ICE or assertion predicates, latest-nightly checks, and optional bisection.
- Compare check, build, and test outcomes for a pinned project corpus with BLAKE3 tree identities.
- Inspect breakpoints, stack frames, and local values through the LLDB Python SB API.
- Compile syntax-aware source mutations with explicit corpus identities and failure contracts.
- Check memory validity with Miri or AddressSanitizer before native compiler comparisons.
- Compile and execute an explicit target through Wasmtime, an emulator, the host, or a dedicated SSH endpoint.
- Add the pinned validation toolchain, validation shell, and native validation and debugger checks.
- Add backend selection to source revisions and MIR executable comparisons.
- Add a matrix command that runs revisions, MIR, conformance, and corpus checks across Rust backends.
- Add a Linux matrix check for the cg-gcc backend.

## 0.1.0

- Add a deterministic integer case generator with Rust and CLIF output.
- Compare the model, Cranelift interpreter, three native optimization modes, and two rustc optimization levels.
- Add optional ra-jit and rustd adapters with explicit compiler evidence.
- Preserve failure bundles, source snapshots, command output, and replay configuration.
- Bound process output and stop Unix process groups at timeout.
- Collect Cranelift compiler coverage through cargo-llvm-cov and LLVM JSON export.

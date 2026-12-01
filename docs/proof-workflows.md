# External proof workflows

[Documentation index](index.md) · [Formal verification](formal-verification.md) · [Validation protocols](validation.md)

Topics: [Ecosystem](#ecosystem), [Translation](#translation), [Provenance](#provenance), [Mutants](#mutant-matrix), [Repair](#repair), [Corpus](#fixed-corpus), [Harbor](#harbor).

All commands start at the repository root.
Use new output directories and replace example paths with real paths.
Build first with `cargo build --locked`.
See [validation](validation.md) for compiler protocols, lifecycle controls, and general validation.

## Local reuse for LLVM pair inputs

Use [the proof reuse driver](../validation/llvm_pair/proof_reuse.py) with a local store, an LLVM pair request, and a JSON observation profile.
Supply the lab and Clang executables, the pinned Alive2 executable and digest, and the producer digest.
Run `python3 validation/llvm_pair/proof_reuse.py --help` for the full option list.

The driver binds the ordered module bytes, relation, observation profile, and tool settings to one key.
A hit supplies checked input bytes and a historical report. It does not supply a new acceptance verdict.
The driver runs [the LLVM pair check](validation.md#caller-supplied-llvm-pairs) again in a new output directory. A missing checker leaves the verdict unaccepted.

The observation profile is part of the cache key. It does not extend the scope of the LLVM result.

## Check a scalar rewrite theorem

The [scalar rewrite gate](../validation/scalar_rewrite_rules/run.py) checks universal double XOR cancellation for `BitVec 64`.
Supply the pinned Lean archive and local checker profiles. Use a new output directory.

```sh
RULE_RUN="$(mktemp -d)"
python3 validation/scalar_rewrite_rules/run.py validation/scalar_rewrite_rules/accepted.lean \
  --archive path/to/lean-4.33.1-darwin_aarch64.zip \
  --profiles .tools/lean-recheck/profiles.json --out "$RULE_RUN/accepted"
```

The receipt separates admission, export, official replay, and independent replay. It binds the exact elaborated theorem and its axiom dependencies.
This receipt covers source semantics only. It does not check a step checksum or an LLVM pair.

## Ecosystem

`ecosystem` drives external runners and encodes no proofs.
`verdicts` runs Vermilion `scripts/run_differential.py` for Verus and Lean comparisons and records runner identity and exit code.
An absent `--vermilion-root` reports `unavailable`. The detail names the expected script path.
An ecosystem refusal detail ends with one full stop.
The Lean lane needs Lean `4.33.1`, Lake, and built Vermilion.
Its pinned Mathlib cache uses about 8 GiB.

This setup targets Apple Silicon macOS.
Select the corresponding elan archive on other hosts.
The clone does not pin Vermilion, so retain tool identities.
This global Lean setup differs from isolated [statement audits](formal-verification.md#statement-audits).

```sh
mkdir -p "$HOME/.elan/bin"
curl -fL -o elan.tar.gz \
  https://github.com/leanprover/elan/releases/latest/download/elan-aarch64-apple-darwin.tar.gz
tar -xzf elan.tar.gz -C "$HOME/.elan/bin"
"$HOME/.elan/bin/elan-init" -y
"$HOME/.elan/bin/elan" toolchain install leanprover/lean4:v4.33.1
"$HOME/.elan/bin/elan" default leanprover/lean4:v4.33.1
git clone https://github.com/ilyasergey/vermilion.git
(cd vermilion && PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH" ./scripts/build.sh)
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH"
```

The commands inherit `PATH`.
Use new checkout and archive paths.

```sh
./target/debug/compiler-lab validate ecosystem \
  --out runs/ecosystem-verdicts --timeout-ms 3600000 \
  verdicts --vermilion-root vermilion --python /usr/bin/python3
./target/debug/compiler-lab validate ecosystem \
  --out runs/ecosystem-specs \
  specs --spec-check path/to/verus-spec-check
./target/debug/compiler-lab validate ecosystem \
  --out runs/verus-corpus \
  corpus --corpus verified-src/ --verus bin/verus
```

`specs` runs `cargo test` in a project with property, fuzz, model-check, and mutation harnesses.
`corpus` runs `verus --no-verify --crate-type=lib` for each Rust source.
It records accepted and rejected sources in `corpus.json` and skips `target`, `.git`, and `generated`.
A rejected source fails the command.
Frontend acceptance is not verification.
Missing checkouts, scripts, manifests, or binaries produce `unavailable` with exit 1.

See [versioned snapshots](validation.md#snapshots) for MIR, LLBC, and VIR capture, diffs, and churn.

## Translation

`pipeline` reuses Charon and Eurydice and contains no Rust-to-C translator.
It generates probes, translates them, compiles C at O0 and O2, and compares results with rustc.
Provide compatible tools and a glue header.

```sh
./target/debug/compiler-lab validate pipeline \
  --charon bin/charon --eurydice bin/eurydice \
  --glue-header include/eurydice_glue.h --cases 1 --out runs/pipeline
```

`pipeline.json` records observations.
Evidence includes Charon, Eurydice, rustc, and generated C hashes.
A Charon crash records a `charon` stage failure with the diagnostic, retained source path and hash, and Charon identity.
A Charon LLBC rejection is `extractor_rejection`; only a `translator_crash` is a crash-reducer target.
The LLBC error message is retained; an unsupported message is `unsupported_input`.
A Rust reference disagreement records a `reference` stage failure and stops before the C stage.
A changed Charon binary fails the recheck even when the diagnostic is unchanged.
A stage failure is `localized`; a successful replay is `reproduced`. No report claims a confirmed upstream defect.
A retained stage failure replays with `--recheck`; the source hash, tool identity, and diagnostic signature must match.
`--recheck` also accepts a reduction out and replays the reduced source.
`--reduce` regenerates smaller Case sizes and retains the first Charon crash that matches the original diagnostic signature.
A C execution disagreement records a `c-execution` stage failure with the failing input and the expected and observed values.
A C compile failure is `target_compiler_failure`; a process timeout is `timeout`.
A sleeping C compiler under a one-second deadline covers the timeout category.
A storage-limited C compiler covers the `resource_exhaustion` category.
Only `execution_disagreement` is a wrong-result reducer target.
`--reduce` also reduces a C disagreement to its failing input and replays the mismatch.
Each case records the source, LLBC, and C paths and hashes, with an explicit mapping status.
It also records the Rust binary and both compiled C binaries with hashes.
The C stage builds a static library and links a separate consumer against it.
Each complete case writes a `bundle.json` beside its artifacts with the tool identities and hashes.
`--replay-bundle` verifies the retained hashes and runs the retained consumer from a clean directory.
A changed retained artifact fails the bundle replay.
A consumer swapped from another case fails the bundle replay.
The bundle declares its C entry and ABI. The replay checks the header for both.
The bundle retains the glue header as a support input. A changed glue header fails the replay.
A stale successful report fails when a retained artifact changes.
A missing bundle artifact fails the replay.
Each bundle retains the per-case command and process records. A changed command fails the replay.
The bundle records the seed, step count, and input and expected vectors.
The pilot marks a missing source-span mapping as `unavailable`.
A tool-supplied LLBC span is retained with its JSON path and stays unverified.
Generated C `#line` directives are recorded as tool-supplied C mappings.
A tool-supplied source hash that disagrees with the retained source marks the mapping `stale`.
Mappings that share a file, start, and end are `merged`; mappings with a missing file or start are `ambiguous`.
Missing binaries produce `unavailable` with exit 1, without substitute tools.
The report keeps each missing binary in `errors`.
Probes use wrapping arithmetic, branches, and bounded loops and cannot panic.
Eurydice makes no guarantee for programs that panic.
Concrete agreement is not a translation-correctness proof.

## Lean minimizer setup

The opt-in Lean diagnostic minimizer is pinned to `kim-em/lean-minimizer` at `93bad50053c63d92f2faca8bec7b6aaf73236f33` and Lean 4.33.1.
Run `validation/lean_minimize/setup.sh`.
The script clones the pinned source, builds the `minimize` executable, and prints the minimizer path, toolchain path, and SHA-256.
`validation/lean_minimize/run.py` runs the fixture profile.
It checks the original guard, runs the minimizer with `--no-sorry`, checks the marker and the reduced guard, and reports hashes, sizes, commands, and outcomes.
`tests/test_lean_minimize.py` runs the profile when the tool is built.
The profile keeps `#guard_msgs` and replays the reduced source cold.
An erased guard fails the original check and the profile outcome.
A toolchain that does not match the project `lean-toolchain` pin fails the profile.
A changed expected message fails the original guard.
The profile retains the minimizer progress log.
The profile uses `--no-sorry` by default and marks a proof-preserving scope.
`--allow-sorry` permits a diagnostic-only artifact and records any new `sorry`.
A reduced source that fails the final guard is rejected.
A new `sorry` fails the proof-preserving outcome; `--allow-sorry` is the diagnostic-only path.
A different reduced diagnostic fails the final guard.
A missing import in the reduced source fails the final guard.
The profile retains the expected message and the Lake configuration.
`--check-each-pass` runs each minimizer pass and checks the guard after each pass.
`--check-each-candidate` checks the current reduced source after each successful step.
The profile records project source hashes and the original and reduced imports.
A minimizer timeout stays a failure and records the timeout.
A storage budget overrun fails the profile and records the byte count.
A local module import fails the pinned minimizer compile check.
The profile records core-import provenance in that case.

## wasm2c translation setup

The optional wasm2c lane uses WABT at `98e3a78739833015c703a749725aade0dc053211`.
Run `validation/wasm2c/setup.sh`.
The script initializes the submodules, builds `wasm2c` with the pinned runtime, and prints the runtime paths and hashes.
`validate wasm2c` encodes one Case module once. It runs the module through wasm2c-generated C at O0 and O2. It also runs the same bytes through the cranelift and spacewasm engines. The report binds the module, toolchain, runtime, generated C, host, and artifacts.
The bounded-buffer profile initializes the exported memory, runs the function per input, and reads the output per invocation. It uses the cranelift, spacewasm, and wasm2c routes.
Tables and imports are deferred.
A trap module traps on the wasm2c C route through a host trap handler and on the Wasm engines. Native faults, timeouts, and setup errors do not count as Wasm traps.
Separate wasm2c instance lifetimes produce the same observations.
A table and indirect call module matches the wasm2c C route and the Wasm engines.
The wasm2c C and Wasm engines bind an imported host function.
A deliberately wrong generated C route fails with the differing input.
`--recheck` rebuilds the retained exact module and reruns the wasm2c and Wasm routes without regenerating the Case module.
Translation, build, and unavailable-tool failures write a failed or unavailable report.

## Provenance

`provenance` links function fingerprints across Verus VIR and Charon LLBC and encodes no proofs.
Provide a corpus and both frontend binaries.
An absent binary reports `unavailable` with exit `1`. The error names its path.
An absent repair manifest is an invalid argument with exit `2`. The error names its path.

```sh
./target/debug/compiler-lab validate provenance \
  --out runs/provenance \
  records --corpus corpus/ --verus bin/verus --charon bin/charon
./target/debug/compiler-lab validate provenance \
  --out runs/provenance-attrib \
  attrib --corpus corpus/ --after-corpus corpus-next/ \
  --before-verus bin/verus-old --after-verus bin/verus-new \
  --before-charon bin/charon-old --after-charon bin/charon-new
```

`--stage` accepts `vir`, `simple`, `poly`, or `sst` and defaults to `vir`.

`records` writes `provenance.json`.
Attribution writes `before.json`, `after.json`, `attribution.json`, and `attribution.md`.

| Label | Meaning |
| --- | --- |
| `proof-front-end` | Only VIR changed |
| `executable-front-end` | Only LLBC changed |
| `both-front-ends` | Both fingerprints changed |
| `source-and-front-end` | Source and at least one fingerprint changed |
| `source` | Only source changed |
| `added`, `removed` | Function exists in one cell only |
| `producer-nondeterminism` | Identical source produced a changed fingerprint |

Reports name the first changed token, such as `297: ReadPlace -> Binary`.
Known producer metadata does not enter fingerprints:

```text
:async_ret  :hidden  :extra_dependencies  :ret
:outer_ret  :inner_ret  :ens_has_return
:unwind_spec  :atomic_update
:exec_assume_termination  :impls_cannot_extend_spec  :is_drop
```

New fields need explicit list entries.
For `verus!` syntax, Charon can report an LLBC error while VIR remains comparable.
A source with no accepted frontend fails the command.
Mutation coverage needs one `verus-spec-check` project per cell with the same function leaf names as the corpus.

```sh
./target/debug/compiler-lab validate provenance \
  --out runs/provenance-mutation \
  attrib --corpus corpus/ --after-corpus corpus-next/ \
  --before-verus bin/verus --after-verus bin/verus \
  --before-charon bin/charon --after-charon bin/charon \
  --before-spec-project project-before/ --after-spec-project project-after/ \
  --mutation-target-dir runs/provenance-mutation-target
```

Use a new mutation target directory.
The harness prints killed and total mutants per function.
`guarded-drift` means no mutant survived, and `blind-spot` means at least one survived.
Cross-verifier verdicts remain `unavailable` because Vermilion measures its own corpus without per-function mapping.
Use `validate ecosystem verdicts` for whole-corpus results.
Fingerprint attribution proves neither semantic equivalence nor proof truth.

## Mutant matrix

`oracle-matrix` checks body mutants through runtime properties, pinned Verus SMT, and Vermilion Lean.
It writes no mutator, SMT encoding, or Lean encoder.
Provide a spec project, built Vermilion, Lean 4.33, Lake, and Verus binaries.
Place `~/.elan/bin` and `~/.cargo/bin` on `PATH`.
Use `--rust-toolchain` if the checkout needs another Rust version.

```sh
./target/debug/compiler-lab validate oracle-matrix \
  --out runs/oracle-matrix \
  --min-free-mib 128 --max-storage-mib 4096 --timeout-ms 180000 \
  --spec-project project/ --vermilion-root vermilion \
  --cross-verus path/to/old/rust_verify --limit 512
```

The project runs `cargo test --lib --no-run` with `VERUS_SPEC_CHECK_PRINT_EXPANSION=1`.
The command parses the expansion, copies the project, removes `#[vcheck` lines, and adds runtime probes.
Each probe calls `__vcheck_mutant_run_<index>_<function>`.

| Verdict | Meaning |
| --- | --- |
| `pass` | Prover accepted the mutant |
| `fail` | Prover rejected the mutant |
| `unknown` | Lean automation did not close the goal |
| `unsupported` | Vermilion refused the construct |
| `translation` | Translation stopped before Lean |
| `error` | Command or tool failed |

`unknown` is not false.
Vermilion leaves failed automation goals as `sorry`, and the command reads that message.
`pass` and `fail` need closed obligations.
`both-accept` identifies a surviving mutant accepted by both provers.
A runtime kill accepted by both provers receives `proof-blind-spot`.
The cross-version column and summary record differences between two Verus binaries.

`matrix.json` and `matrix.md` contain results.
`runtime-evidence.json` retains inputs, clause witnesses, property failures, and upstream counterexamples.
Records bind contracts, sources, dependencies, executables, and tools.
Missing evidence remains explicit, and an absent replay artifact names its path.
The command parses each original declaration with `verus-syn`.
A comment or a string literal cannot supply a contract.
An exact or uniquely qualified name selects the declaration.
An ambiguous or unsupported layout reports an error.
`contract_extraction` identifies the extraction that supplied `contract_blake3`.
Old evidence with `text-find-1` keeps its historical meaning, and replay refuses an unknown extraction identity.

```sh
./target/debug/compiler-lab validate oracle-matrix \
  --out runs/oracle-replay --timeout-ms 180000 \
  --replay runs/oracle-matrix/runtime-evidence.json --witness witness-identity
```

Replace `witness-identity` with a retained identity and preserve the runtime project and executable.
Replay repeats the deterministic proptest ChaCha prefix and checks the exact input, attempt, property event, and outcome.
Property reach means clause evaluation.
Implication engagement remains unmeasured.
A surviving mutant does not establish the property.

## Repair

### Semantic non-regression

`repair-semantics` checks a caller-owned repair policy against a finite codec domain.
The manifest binds both implementations, the domain axes, the defect predicate, and the checker profile.
Inside the defect region, the candidate must match the independent specification.
Outside it, the candidate must preserve the original observation, and the original must match the specification.
A changed domain, defect predicate, or observation relation changes the task digest, and the run stops as a task change.
A positive repair and eight controls run: `reject_all`, `constant_empty`, `swallow_errors`, `truncate_output`, `refuse_defect`, `outside_change`, `panic_on_defect`, and `loops_on_defect`.
Each control must fail its required obligation.
Termination is reported separately as bounded by enumeration.
A manifest that requires termination sets the termination status to checked by construction.
A step budget bounds each candidate call, and a candidate that exceeds it records `budget-exceeded` for its case.
The `loops_on_defect` control must exceed the budget, and the positive repair must stay within it.
Each candidate runs in a child process under the session process timeout, so a candidate that ignores the budget is killed and reported as a timeout.
The `--hostile` worker flag exercises that path and must not be used in a normal run.
The safety status reports any panic in the enumerated domain, and the `panic_on_defect` control must fail its obligation.
The profile covers the enumerated inputs only, and it does not authorize a different compiled artifact.
The report keeps both identities, the task digest, and separate useful-behavior, preservation, correction, safety, and termination statuses.
The tracked `validation/repair_semantics/receipt.json` records the spec-quality decision.
The run also compiles a small artifact from a frozen C source and compares its output with the model on every input.
The report records the compiler name, the artifact digest, and the match count.
A matching artifact is an observation, not a translation theorem.

```sh
./target/debug/compiler-lab validate repair-semantics \
  --manifest src/validation/repair_semantics/policy.json \
  --out runs/repair-semantics
```

### Generator-neutral submission

`repair submit` accepts one caller-owned source candidate without an ExVerus installation or status files.
The manifest binds the task, the original source, an optional harness, the edit mode, the candidate source, and informational generator provenance.
An implementation repair also needs a caller-owned repair-semantics policy.
The command runs that policy and checks its fresh report before the verifier.
A missing, stale, or failing report rejects the submission.
Paths resolve against the manifest directory.
The action delegates to the same frozen gate as the corpus path, so both intakes produce the same per-candidate decision and retained evidence.
The edit mode and the command flag must agree, and a disagreement is an invalid argument.
The report separates the process outcome, the candidate acceptance, the proof status, and the generator note.
An absent pinned verifier reports `unavailable`.
This is source-level contract evidence.
An optional `artifact` section consumes a retained `verus-artifact` report, bundle, and object.
The section names the report, bundle, object, and five SHA-256 identities.
The gate recomputes the candidate source, object, bundle file, and function byte digests.
It also checks the report outcome, claim, HOL identity, and Verus version.
The run retains copies of the report, bundle, and object under `artifact/`.
A missing, stale, or mismatched proof returns `harness_error`.
The [artifact submission](../src/validation/repair/submissions/artifact/submission.json) is the control.
This binds one source to one object.
It does not prove rustc, Verus, or a universal bridge.
An optional `recheck` section names the retained run and the HOL checker root.
The gate then runs `verus-artifact --recheck` and requires a fresh pass.
The fresh report records that Verus and rustc did not run.
The [recheck submission](../src/validation/repair/submissions/artifact/submission-recheck.json) is the control.
Without `recheck`, the gate consumes the retained proof only.
The external consumer reads `verus-artifact`, `repair-submit`, and repair run/recheck reports.
For an artifact report it requires the claim, source, object, bundle, function byte, and HOL identities.
For a repair submission or a repair run/recheck report it requires the accepted rows, a clean summary, the claim contract, the trace, and the refinement.
It does not rerun the proof checkers.
The submission report also keeps the production admission core digest and its finite refinement theorem.
The `repair-protocol` check enumerates every typed evidence record and compares the core decision with the protocol decision.

An implementation repair also requires `--semantic-policy`.
The policy path resolves against the submission manifest directory.
The manifest declares the policy digest in `semantic.policy_blake3`.
The action retains `submission.json` in the run directory.
It also retains the exact policy bytes in `semantic-policy.json`.
A changed policy digest rejects the submission as a task change.
The submission manifest names the digest in this form:

```json
{"semantic":{"policy_blake3":"<64 hexadecimal characters>"}}
```

The command runs the repair-semantics profile in the submission output directory.
It checks the fresh report before any verifier run.
A missing, stale, or failing report rejects the submission.
The report keeps the policy digest, report digest, task digest, source digests, and the separate statuses.
The semantic gate is part of the executable-policy obligation.
It does not authorize a compiled artifact.

```sh
./target/debug/compiler-lab validate repair --out runs/repair-submit submit \
  --rust-verify .tools/verus/verus --vermilion-root .tools/verus \
  --manifest src/validation/repair/submissions/example.json
```

### Inputs and setup

`repair` drives ExVerus counterexample-guided repair as a separate program.
It generates no proofs itself and checks new candidates with pinned Verus and Vermilion Lean.
Supply a caller-owned `--originals` manifest with relative paths:

```json
{"schema":1,"tasks":{"task-name":{"source":"original.rs","harness":"acceptance.rs","postcondition_style":"native"}}}
```

`harness` is optional.
`postcondition_style` defaults to `native` in original tasks and corpus cases.
Use `legacy` for old mutable-reference postconditions.
The checker binds this setting to contract identity and adds compatibility attributes only to checked source.
Frozen inputs remain unchanged.
A repair refusal detail ends with one full stop.

Proof-only repair is the default.
Before ExVerus starts, the checker freezes contracts, specification definitions, original assertions, and caller harnesses.
Lynette compares executable code.
`--allow-implementation-repair` allows executable changes only with a frozen harness.
This option belongs to the ExVerus program, not to `compiler-lab validate`.
With `--allow-implementation-repair`, also supply `--semantic-policy`.
The command runs the repair-semantics profile once before ExVerus.
A missing or failing report stops the run before any candidate check.
Each candidate row keeps the semantic evidence.
Contracts, specification definitions, and original assertions must remain unchanged.

Assertion checks preserve scope and previous statements and use the original harness.
Context comparison excludes loop proof clauses but preserves loop guards, bindings, and executable statement prefixes.

Follow the ExVerus README for full setup.
Use Python 3.12 because `tiktoken` fails on Python 3.14.
The older Verus release below needs Rust 1.88.0 and a separate Lynette build.
This example targets Apple Silicon macOS and uses new checkout and extraction directories.

```sh
git clone --depth 1 --recurse-submodules --shallow-submodules \
  https://github.com/claudeyj/exverus.git
(cd exverus && "$HOME/.local/bin/uv" sync --python 3.12)
curl -fL -o verus.zip \
  https://github.com/verus-lang/verus/releases/download/release/0.2025.07.12.0b6f3cb/verus-0.2025.07.12.0b6f3cb-arm64-macos.zip
unzip -q verus.zip -d verus-2025
rustup toolchain install 1.88.0-aarch64-apple-darwin --profile minimal
cargo build --manifest-path exverus/verus-proof-synthesis/utils/lynette/source/Cargo.toml
export PATH="$PWD/verus-2025/verus-arm64-macos:$HOME/.local/bin:$PATH"
export VERUS_PATH="$PWD/verus-2025/verus-arm64-macos/verus"
export VERUS_ROOT="$PWD/verus-2025/verus-arm64-macos"
export LYNETTE_PATH="$PWD/exverus/verus-proof-synthesis/utils/lynette/source/target/debug/lynette"
export OPENAI_API_KEY=...
(cd exverus && source ./setup.sh && uv run vinv check --strict)
```

ExVerus finds `verus` through `shutil.which`, so `VERUS_PATH` alone is not enough.
Set `VERUS_ROOT` to that release to avoid incompatible `vstd` selection.
The lab inherits the environment.
Place uv, rustup, and Lake on `PATH`, or supply `--uv` for uv.
API keys and omp Codex OAuth credentials are not interchangeable.
A historical local subscription adapter is not a supported API-key replacement here.

The clone does not pin ExVerus.
Retain tool identities or use the fixed corpus revision below.
The CLI defaults `--rust-toolchain` to `1.96.0` for runtime libraries.
Select the version that matches Verus, with `1.88.0` for the older setup above.

```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair --timeout-ms 3600000 \
  run --exverus-root exverus \
  --rust-verify verus-2025/verus-arm64-macos/rust_verify \
  --rust-toolchain 1.88.0 --vermilion-root vermilion \
  --originals original-tasks.json --model gpt-4o --source CLEANED_VB --debug
```

### Acceptance and sandbox

Both `run` and `recheck` need all six gates:

| Gate | Evidence |
| --- | --- |
| Frozen obligations | Original contracts, specification definitions, assertions, and harnesses remain intact |
| Executable policy | Lynette accepts proof-only edits, or implementation repair uses a frozen harness |
| External result | ExVerus reports `verification_pass` |
| Native Verus | Pinned `rust_verify` accepts with `--no-cheating` |
| Lean proof | Vermilion closes every obligation |
| Assumption audit | Lean compiles modules and accepts only `propext`, `Classical.choice`, and `Quot.sound` |

Unresolved goals produce `unknown`, not counterexamples, and receive no acceptance.
Reports separate contract rejection, unsupported constructs, checker errors, and accepted proofs.
Only status files written after `run` starts count because ExVerus can cache old results.
Use `--verus-z3` if no sibling Z3 exists.

The checker copies source, scripts, and local build products into a private workspace.
An OS sandbox blocks network access and writes outside the candidate case.
Shared dependencies remain read-only.
ExVerus can write only results, uv cache, and its isolated temporary directory.
The launcher uses `uv run --no-sync` to preserve its environment as read-only.

`checker.json` binds artifacts, tool versions, environment, proof support, and assumption policy.
Candidate claims bind original source, preserved obligations, checked source, harness, and checker hashes.
Normalized VIR fingerprints remain separate, and cases retain acceptance traces.
The OS, dynamic loader, native tools, and reused semantics remain trusted.
Source-level acceptance proves neither native binaries nor compiler correctness.

### Native proof provenance

After native audit success, `claim.lean_audit.proof_provenance` records a candidate-relative path and BLAKE3 digest of exact `proof-provenance.json` bytes.
Native Lean extracts declaration references from checked types and available proof bodies.
The graph separates type edges, body edges, module ownership, and each root's axiom closure.
It retains Rust spans, assertion IDs, theorem names, and obligation statement hashes.

Identities bind the case, checker, checked source, manifest, extractor, and compiled modules.
Snapshots and available companion files remain under case-local `proof-modules/`.
Trusted library modules reuse checker hashes, and case identities separate reused declaration names.
Read-only snapshots preserve earlier proofs after shared cache changes.

Status is `complete`, `partial`, or `unavailable`.
Missing references, unavailable expected bodies, or unresolved modules prevent `complete` status.
Provenance failure does not change acceptance, and unproved cases receive no graph.
Edges record `Expr.const` references, not premise necessity or every structural kernel dependency.
Local premise binders are not global axioms.
This feature adds no Verus proof certificates.

### Recorded support and limits

Shared sequence lemmas cover positivity, prefixes, final elements, and complete prefixes.
Signed-integer lemmas cover range widening and casts.
They reuse Vermilion and Lean libraries.
A recorded private Vermilion patch first normalizes range predicates and conditionals but preserves folded spec functions and machine clips.
The existing rewrite strategy follows only after failure.
Statements, hashes, and proof budgets remain unchanged.

Bounded `seq_updates` attempts reuse sequence-update equations and exclude quantified element-range hypotheses.
Failure restores the original context.
Bounded `seq_reflection` derives reflected indices from three regions and reduces remainders only after interval checks.
Bounded `seq_push` separates old prefixes and final elements through index equations.
Its division identity needs a nonnegative numerator below the modulus and a positive divisor.

The ladder removes exact duplicate propositions before the hypothesis-count check.
The node cap still measures the full original context.
Hypothesis caps and budgets remain unchanged.
Conditional prefix equalities use grind patterns, not global simp rewrites, which can block recursive spec equations.
Native audits reject `sorryAx` and all axioms outside policy.

A recorded adapter patch compiles before identity capture.
Leading unconditional loop-head reference resolutions work only if the reference remains unchanged.
A private Verus copy exposes the existing assignment-analysis API for loop-local mutation checks.
The adapter rejects target aliases, reference rebinds, returned-reference prophecies, unsupported destinations, and unknown effects.
It accepts disjoint reference copies and mutable calls.
The loop-exit resolution rule remains unchanged.

The adapter builds offline in the sandbox with the checkout's toolchain and cached Cargo dependencies.
Integer bounds support literal widths 8, 16, 32, 64, and 128 through existing literals without new axioms.
Symbolic and other widths receive refusal.
Word bounds use the fixed 64-bit model, and explicit 32-bit word bounds receive rejection.
Default symbolic architecture means the 64-bit specialization, not both architectures.
Checker evidence records this scope and patch.

### Recheck

Skip external generation for an existing run:

```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair-recheck --timeout-ms 180000 \
  recheck --results-dir path/to/exverus/results/pipeline_debug/gpt-4o/CLEANED_VB \
  --rust-verify path/to/rust_verify --vermilion-root vermilion \
  --originals original-tasks.json --lynette path/to/lynette
```

Supply matching `--rust-toolchain` and `--verus-z3` options when necessary.
Missing ExVerus, uv, Verus, Vermilion, rustup, or Lake produces `unavailable` with exit 1.
The report names the missing item.
Rechecks use the same gates, not copied success markers.

## Fixed corpus

`repair corpus` checks a fixed manifest through the same gate without candidate generation or model calls.
The [manifest](../tests/fixtures/repair-corpus/manifest.json) selects two saved generated candidates, nine published references, and eight synthetic controls.
Domains include arithmetic, Booleans, sequences, loops, early returns, and mutable references.
Each source, candidate, and external status record has a pinned BLAKE3 identity.

ExVerus uses revision `4e513a1c49e8ba0731a4e23b3b9fe4e20662cd8c`.
That revision lacks the two local pipeline outputs.
Preserve their Rust files and status records at the manifest paths.
External source files remain untracked because redistribution terms are unclear.
A fresh checkout alone cannot supply these artifacts.

```sh
./target/debug/compiler-lab validate repair \
  --out runs/repair-corpus --timeout-ms 3600000 \
  --min-free-mib 64 --max-storage-mib 2048 \
  corpus --manifest tests/fixtures/repair-corpus/manifest.json \
  --exverus-root path/to/exverus --rust-verify path/to/rust_verify \
  --vermilion-root vermilion --lynette path/to/lynette
```

The command rejects missing or changed artifacts before checker execution.
It freezes inputs and obligations and uses one isolated checker for the full set.
`corpus.json` records frozen inputs.
`report.json` separates saved candidates, references, controls, and verdict classes.

Saved candidates need real ExVerus success records, while references and controls claim no ExVerus success.
Only saved `sum_negatives` records a counterexample-repair phase.
Saved Diffy records initial-generation success.
Baseline success needs matching control outcomes and no checker error.
It does not mean every candidate has a proof.

Unresolved proofs remain `unknown`, and unsupported cases remain unaccepted.
The manifest declares `proved` for both saved candidates and nine references.
That declaration is an expected result, not current-checker evidence.
Frozen source bytes, contracts, and executable bodies must remain unchanged.

| Reference | Property and support |
| --- | --- |
| Array copy | Length and element preservation after vector construction and repeated `push` |
| Concatenation | Two-source indexing, branch-dependent values, and `usize::MAX` |
| Append | Prefix preservation, final element, and an 8-bit modulo counter through shared `last_push` facts |
| Split | Two subrange equalities after separate loops and tuple return, with `Vermilion.Seq.subrange_push` |
| Conditional average | Three Boolean branches, unsigned division, and mutable-vector prefix preservation through shared push-prefix support |
| All elements equal | Quantified Boolean result, early false return, and final true result |

Array copy and all-elements-equal need no verifier or proof-library changes.
References use the frozen-contract gate without source, contract, or theorem-statement changes.
Two controls prove legacy updated-value semantics and stable snapshots across disjoint mutable updates.
Five false claims must remain `unknown` and unaccepted.
Contract weakening must receive rejection before proof checks.

## Harbor

[Harbor](https://docs.harborframework.com/tasks/verifier) supplies agent trials and numerical rewards, not proof semantics.
It is not a fixed-corpus dependency.
A live-agent comparison can use Harbor as an external controller with a separate verifier environment.
That verifier must call the existing acceptance gate.
Rewards cannot replace acceptance or expand its trust boundary.

## Source

[Formal verification article](https://www.anthropic.com/research/formal-verification) describes fixed claims, external generation, independent checks, and proof-library reuse.

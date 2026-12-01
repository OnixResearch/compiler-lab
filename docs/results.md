# Results and evidence

[Documentation index](index.md) · [Compiler workflows](workflows.md) · [Report a defect](../CONTRIBUTING.md#report-a-defect)

Start with the command's report, not only its terminal summary.
Identify the reference, candidate, requested configuration, and recorded outcome before you attribute a failure to a compiler.
Keep the complete output directory when a result needs reproduction.

## Contents

- [Campaign reports](#campaign-reports).
- [CI report exports](#ci-report-exports).
- [Case reports](#case-reports).
- [Integer precision](#integer-precision).
- [Replay bundles](#replay-bundles).
- [Outcomes](#outcomes).
- [Exit codes](#exit-codes).
- [Triage a failure](#triage-a-failure).
- [Validation and proof reports](#validation-and-proof-reports).
- [Current delivery gates](#current-delivery-gates).
- [Native feedback and score reports](#native-feedback-and-score-reports).
- [Unavailable external targets](#unavailable-external-targets).
- [Unavailable model evaluations](#unavailable-model-evaluations).
- [Share evidence](#share-evidence).

## Campaign reports

`run` appends one case report per line to `campaign-cases.jsonl`.
It flushes the case record before it replaces `campaign-progress.json` with a rename.
This checkpoint has schema 1, status `partial`, and the requested, completed, passed, failed, and unverified case counts.
Read only the first `completed_cases` lines. Ignore later bytes and temporary files.

At completion, `run` copies the committed records in order into a temporary report and renames it to `campaign.json`.
A checkpoint does not establish a pass, even if all requested cases passed.
Older versions also wrote partial reports to `campaign.json`. Compare the requested and completed counts when you read those reports.
A rename prevents a partial read. It does not guarantee recovery after a power loss.

| Field | Interpretation |
| --- | --- |
| `schema` | Campaign report format version |
| `lab_version` | compiler-lab package version |
| `cranelift_version`, `wasmtime_version` | Embedded compiler and runtime versions |
| `host_os`, `host_arch` | Host operating system and architecture |
| `config` | Lane, compiler selections, toolchain, paths, and process timeout |
| `tools` | Requested paths, executable identities, version commands, and native version output. |
| `seed`, `size` | Initial seed and generated instruction count |
| `requested_cases`, `completed_cases` | Requested workload and recorded progress |
| `passed_cases`, `failed_cases`, `unverified_cases` | Completed case classifications |
| `failure_groups` | Bundle names grouped under a 16-character digest of backend, outcome, phase, and exit codes |
| `failure_subgroups` | Bundle names grouped under a 16-character digest of the versioned failure signature |
| `failure_signatures` | Each digest and its inspectable backend, phase, outcome, process status, normalized diagnostic, and value witness |
| `results` | Ordered per-case reports |
| `detail` | Summary of the requested cases and the campaign outcome |

The campaign advances the seed for each case with unsigned wrap semantics.
Each completed case increments one counter. A failure takes precedence over `unavailable` and `unverified`, regardless of backend order.
The case outcome names the first failure, and the detail identifies its backend. All observations stay in their original order.

With no failure, a case with an unresolved observation counts as unverified and retains the first unresolved outcome.
A pass needs at least one value vector and a `pass` outcome for every observation.
Checked CLIF observations also need successful IR verification, allocation checks, and compilation.
Without a failure or enough evidence for a pass, the case outcome is `unverified`.

The campaign also gives failures precedence across cases. It reports `pass` only after all requested cases pass.
A failed case count does not establish a compiler defect.
Failure groups are diagnostic categories, not unique-bug counts.
Subgroups and signatures are diagnostic clusters, not confirmed unique bugs.

A signature keeps its process status and exit codes.
A diagnostic identity keeps the exact message and location.
The only normalized field is the numeric panic thread identifier.
A value mismatch witness keeps the exact input, its expected and observed output words, the buffer words, and the output lengths.
Reports can add these optional fields without a campaign schema change.
Historical readers can ignore them.
A historical campaign report can omit these fields, and a consumer must not require them.

A single case can contribute more than one failed observation.

### CI report exports

Use [the campaign exporter](../nix/export-campaign-reports.py) to write JUnit XML, SARIF 2.1.0, or both from a complete campaign report.
Use `RUN_DIR` from the quick start:

```sh
python3 nix/export-campaign-reports.py "$RUN_DIR/comparison/campaign.json" \
  --junit "$RUN_DIR/campaign.xml" --sarif "$RUN_DIR/campaign.sarif"
```

The exporter does not run compilers. It rejects checkpoints, partial reports, and inconsistent case counts.
JUnit uses one test per case and keeps every backend observation in the details.
SARIF records findings and unresolved observations separately. It adds a source location only when the campaign records one.

Portable evidence properties encode full 64-bit words as decimal strings.
JUnit marks `json-ascii-v1` in `evidence_encoding`. Decode the suite's `campaign` property and each case's `system-out` with a JSON reader to restore control characters.
Check [the disclosure rules](#share-evidence) before you upload either export.

### Index campaign history

Use Python 3 to index campaign reports in a local SQLite database.
The database does not replace the original reports.
Use a stable key that identifies one run across snapshots:

```sh
python3 nix/campaign-history.py ingest --db "$RUN_DIR/history.sqlite" \
  --run-key first-comparison "$RUN_DIR/comparison/campaign.json"
python3 nix/campaign-history.py query --db "$RUN_DIR/history.sqlite"
```

A second import of the same report does not add cases. To index a checkpoint, use `ingest --partial` with `campaign-progress.json` and its journal. Use the same key for the final report.

By default, queries count only final cases. An empty selection has no rate. Coverage and time use separate series for each measurement identity.
Use `query --help` for date, lane, and measured compiler filters.

### View offline campaign evidence

Use [the dashboard renderer](../nix/render-campaign-dashboard.py) with a local evidence root and a new output directory. Open `index.html` in a browser.

```sh
python3 nix/render-campaign-dashboard.py --root "$RUN_DIR" \
  --report comparison/campaign.json --out "$RUN_DIR/dashboard"
```

Supply `--history` to include a history query result from the same evidence root. The dashboard keeps different coverage maps in separate series.
Only a matched retained witness can supply reduced source or exact expected and actual words.
The default dashboard is private. Use `--public` for an empty public projection or supply explicitly reviewed text and its SHA-256.

For the four-case quick start, this projection describes a successful complete campaign:

```json
{
  "requested_cases": 4,
  "completed_cases": 4,
  "passed_cases": 4,
  "failed_cases": 0,
  "unverified_cases": 0
}
```

The full report contains configuration and case evidence beyond these fields.
The following optional inspection command needs Python 3.
Use `RUN_DIR` from the [quick start](../README.md#quick-start) or [setup tutorial](getting-started.md#run-a-first-comparison):

```sh
python3 - "$RUN_DIR/comparison/campaign.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as stream:
    report = json.load(stream)
keys = ("requested_cases", "completed_cases", "passed_cases", "failed_cases",
        "unverified_cases")
print(json.dumps({key: report[key] for key in keys}, indent=2))
PY
```

A normal passing campaign records case results without a separate replay bundle for every case.
Use `generate` to preserve a specific input bundle, or `guided` to retain a coverage corpus.
Failed campaign cases receive bundles under `failures/`.

## Case reports

Each campaign result and each executed bundle's `report.json` contains a case report.
Its main fields are `schema`, `seed`, `expected`, and `observations`.
`expected` contains the shared integer model's result vector.

Each observation records `backend`, `phase`, `outcome`, `values`, and `note`.
`process` and `rust_run` records supply process evidence.
`compile_process` preserves successful compilation separately when an external program executes.
A missing value vector can reflect a build, execution, availability, or evidence failure.
Do not treat a missing vector as numeric agreement.

Bend, Rocq, and F* checks and extraction have separate `verify` and `extract` observations.
Those observations carry those phase names.
Successful frontend observations have no numeric vector.
A passing case must also contain runtime results that match the model.
Frontend success alone cannot make a case pass.


When values exist, compare `values[index]` with `expected[index]`.
The corresponding input is `case.json`'s `inputs[index]` in the saved bundle.
Preserve input order because it binds numeric results to input pairs.
The expected vector is not another candidate compiler.

Read the note and phase with the outcome.

| Phase | Meaning |
| --- | --- |
| `compile` | The compiler program ran |
| `compile_and_execute` | One worker compiled and ran the case |
| `execute` | A compiled program ran |
| `interpret` | The Wasm interpreter ran the module |
| `artifact` | The compiler exited without an eligible artifact |
| `launch` | A process did not start. An absent tool gives `unavailable`, otherwise `harness_error` |

A Rust observation reports phase `execute` and keeps its build record under `rust_run`.
A failed Clif or Wasm worker names its last output line or its status in the note.
Inspect process status, exit code, stdout, stderr, elapsed time, and compiler records when present.
An ordinary Cargo success does not establish daemon execution.
A matching reference must also satisfy its integer-model check.

Daemon compiler selection needs complete UTF-8 build stdout and stderr.
Each stream has a one-MiB capture bound. A complete capture at the bound remains eligible.
Truncated output and unknown or invalid encoding cannot establish `backend_verified`.
A successful build and matching execution stay `unverified` when daemon evidence is incomplete.
Native timeout and storage outcomes retain precedence.

### Process observations

Shared process records retain `status`, `exit_code`, `stdout`, `stderr`, and `elapsed_ms`.
The `termination` record uses schema `1` and a tagged `state`.

| `state.kind` | Evidence |
| --- | --- |
| `exit` | The ordinary exit `code`. |
| `unix_signal` | The `signal` number, host `os` and `arch`, and OS `core_dumped` flag. |
| `unknown` | A `reason` of `not_started`, `unavailable`, or `legacy`. |

The controller selects `status` independently of the observed child termination.
Thus a controller timeout or storage stop retains its resource outcome, even when cleanup sends a signal.
The core-dump flag does not establish that a core artifact exists.
The harness does not collect or upload core files.

Historical records without `termination` decode as `unknown` with reason `legacy`.
They cannot establish exact signal replay.
Malformed versions, signal numbers, platform identifiers, and contradictory exit records fail decoding.

`stdout` and `stderr` provide human-readable text.
Lossy conversion can render different byte sequences as the same replacement character.
Exact output checks use the captured encoding evidence instead.

| Field | Evidence |
| --- | --- |
| `stdout_utf8`, `stderr_utf8` | `true` for valid captured UTF-8, `false` for captured non-UTF-8 bytes. |
| `stdout_raw`, `stderr_raw` | The retained non-UTF-8 byte prefix as an array of byte values. |

Raw byte arrays exclude synthetic truncation and storage notices.
A missing encoding flag means unknown encoding, not UTF-8.
Legacy records and redirected stdout retain unknown capture encoding.
They cannot satisfy an exact output comparison.
Contradictory flags or missing raw bytes fail decoding.
A complete capture at the byte bound remains eligible, but a truncation notice cannot satisfy exact output.



## Integer precision

Seeds, input words, expected results, and observed values use unsigned 64-bit integers.
JSON stores those values as numbers, not decimal strings.
JavaScript `Number` cannot represent all integers above `9007199254740991` exactly.

Use an integer-preserving parser for bundles and reports.
The Python standard `json` decoder preserves these integers.
Do not round values before replay, comparison, or hashing.

## Replay bundles

<!-- ste-disable paragraph-length sentence-length -->
| File | Content |
| --- | --- |
| `case.json` | Saved schema, seed, instructions, and input pairs |
| `case.rs`, `case.clif` | Rust and Cranelift source |
| `case.c`, `case.cpp` | Equivalent C11 and C++20 source with explicit integer helpers |
| `case.zig`, `case.go`, `Case.java` | Zig, Go, and Java source |
| `case.ml`, `case.hs`, `case.js` | OCaml, Haskell, and JavaScript source |
| `case.wasm` | Core WebAssembly module |
| `case.swift`, `Case.kt` | Swift and Kotlin/JVM source |
| `case.v`, `case.fst`, `case.lean` | Rocq, F*, and Lean source |
| `case.bend` | Bend source |
| `case.bend.c` | Generated C, when the Bend frontend runs |
| `DriverRocq.ml` | Rocq OCaml driver source |
| `CaseRocq.ml`, `CaseRocq.mli` | Extracted Rocq module, when the Rocq lane runs |
| `DriverFstar.ml` | Extracted OCaml driver for the F* lane |
| `case.fst.checked` | Checked F* output, when the F* lane runs |
| `case.vo` | Compiled Rocq output, when the Rocq lane runs |
| `Extract.v` | Rocq extraction script for the OCaml driver |
| `config.json` | Configuration schema 1, lane, tools, compiler matrix, timeout, and Rust candidates |
| `tools.json` | Captured external tool identities. A lane without external tools records an empty object |
| `report.json` | Execution observations, when execution occurs |
<!-- ste-enable paragraph-length sentence-length -->


The `daemons` array in `config.json` records selected Rust candidates such as `ra_jit`.
Replay reads it, so a candidate survives the bundle.

`generate` creates inputs and configuration without execution.
A generated bundle holds `case.json` and `config.json`.
A generated bundle has no `tools.json` or `report.json`. Replay writes both.
Its bundles select the CLIF lane and contain no execution report.
Failure bundles preserve the configuration that produced the observation.
The output must not reside inside the input bundle.

`replay` reads saved inputs and configuration, then executes the currently available tools.
It records current observations and identities in a new output directory.
It does not restore a historical compiler installation or change the original bundle.
Preserve exact compiler and tool artifacts separately when reproduction needs historical versions.

Rust command archives and workspace snapshots can reside outside the small failure bundle, under the complete campaign output.
Keep the complete output directory when those records matter.
A bundle alone does not guarantee that external daemon, GCC, proof, or private-source prerequisites remain available.

## Native feedback and score reports

Comparison reports use schema 1 and kind `native_candidate_comparison`.
An ordinary native run writes `report.json` with kind `native_candidate`.
They are separate from ordinary case reports and ordinary single-attempt native reports.
`comparison_identity` binds the policy, budgets, and input identities.
`feedback_identity` and `scored_identity` bind the two complete, ordered input records.

| Field | Meaning |
| --- | --- |
| `attempt_budget`, `attempts` | Declared limit and retained candidate submissions |
| `feedback_budget`, `feedback_calls` | Declared limit and actual external feedback checks |
| `feedback_set` | Feedback agreement for the current candidate |
| `first_attempt` | First candidate agreement on the private set after final selection |
| `scored_set` | Final candidate agreement on the private set |
| `final_submission` | Frozen final candidate index, with indices that start at one |
| `proof_admission` | Final-candidate-only proof policy |

Feedback reports state `not_scored` for both private-set outcomes.
Do not count a feedback pass as held-out agreement.
Final reports retain first-attempt failure even when the final candidate passes.
Final feedback evaluation does not count as an external feedback call.
The proof result can reject final admission even when selected outputs agree.
Final scoring uses only the private set. Feedback agreement remains a separate result.

`comparison-run.json` retains policy, submitted sources, external metadata, and input records needed for replay.
Intermediate snapshots contain no scored inputs.
Final snapshots and child score bundles contain private inputs and evaluator counterexamples.
Do not return those files to a generator before the comparison ends.
Each child bundle retains the existing isolation, process, output-buffer, artifact, and proof evidence.
Preserve the complete comparison directory for replay without a model call.

The [consumer example](../examples/consume.py) distinguishes a feedback pass from a scored pass:

```sh
python3 examples/consume.py inspect native-comparison runs/feedback-first/report.json
python3 examples/consume.py inspect native-comparison runs/feedback-final/report.json
```

The first command reports `non_success` for the wrong-result control.
A successful feedback-only report produces `feedback_only`, not `pass`.

The [smoke record](https://github.com/brittonr/compiler-lab/blob/research/learned-compiler/evidence/continuation-verification-20261105E.json) retains the executed comparisons and their source identities.
It includes an overfit rejection and replay without model calls.
The optional final-proof check reaches its deadline after both fresh kernel checks.
That result does not establish complete proof admission.


## External consumer fields

The [compatibility profile](cli-reference.md#external-compatibility-profile) covers selected families, not every `report.json`.
Consumers need `schema`, the recorded configuration, and complete progress before a positive campaign verdict.
Campaign totals must agree with every case result.
An absent report or a partial write is incomplete evidence, not zero failures.

Case readers need `seed`, ordered `expected`, and the complete `observations` list.
Each observation needs its backend, phase, outcome, value vector, and applicable process evidence.
A pass needs exact values and successful process evidence.
Rust candidates also need `backend_verified` and successful build and execution records.
Do not infer agreement from absent values or a failed reference.

Benchmark readers need the family `kind`, schema, workload identities, units, configuration, outcomes, and complete raw samples.
Warm-up samples do not replace measured samples.
Incomplete or failed rows cannot support successful distributions or performance advice.
Internal command layout, diagnostic wording, elapsed times, and failure fingerprints are not stable identifiers.

Resolve documented relative artifact paths from the report directory.
Keep recorded absolute paths unchanged.
Do not execute a command description copied from a report.
Retain the complete output tree when a small bundle lacks command archives or workspace snapshots.
Missing companion evidence prevents its associated claim.

An expected unavailable-tool control can pass its enclosing experiment while its compiler observation remains `unavailable`.
A reduction can succeed while it preserves a failure.
These meanings do not turn negative observations into compiler agreement.
No generic consumer can replace a proof family's checker gates, fresh recheck, axiom policy, or rejection controls.

Validation reports remain a separate inventory.
Compiler, revision, target, source-fuzz, memory, build-system, and C-library checks use their documented family contracts.
Lifecycle, cache, isolation, and repair protocols distinguish model evidence from native observations.
Assembly proofs, binary proofs, Kani, Terrane, statement audits, and repair retain separate proof admission.
The external example rejects these unsupported families rather than reuse campaign acceptance.


## Outcomes

These labels describe differential case observations.
Validation and proof families use more specific labels under their own report contracts.
`unsupported` is one such label, and it names a family that refuses the host or the input form.

| Outcome | Meaning |
| --- | --- |
| `pass` | The execution satisfies its reference checks |
| `mismatch` | Candidate values differ from the reference |
| `oracle_disagreement` | A reference disagrees with the integer model |
| `compiler_failure` | Compilation fails |
| `execution_failure` | The compiled program fails during execution |
| `timeout` | A process exceeds its deadline |
| `storage_limit` | A storage guard stops execution |
| `unavailable` | A requested tool or component is absent |
| `unverified` | Evidence does not establish the requested backend execution |
| `invalid_output` | Output does not satisfy the numeric result format |
| `harness_error` | The lab cannot complete the comparison |

These observations are not confirmed upstream compiler defects.
A failed reference prevents a reliable candidate comparison.
The Clif candidates therefore run only when the reference produced values.
Such a case record then holds one observation, not four.
Unavailable tools, absent backend markers, and resource stops must remain distinct from semantic disagreement.
See [lane references](workflows.md#compare-compiler-results) and [trust limits](architecture.md#claims-and-limits).

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | The command's acceptance conditions pass |
| `1` | The command completes with a non-success result |
| `2` | Invalid arguments, invalid input, configuration failure, or another command error |

A successful reduction returns `0` because it preserves the selected failure.
It does not repair the compiler.
A valid snapshot diff can return `0` even when functions differ.
Expected negative controls can contribute to command success without positive proof acceptance.

Do not infer the reason for code `1` or `2` from the number alone.
Read the report when available and retain stderr when command setup fails before a report exists.

The [unavailable-compiler walkthrough](getting-started.md#exercise-a-failure-control) supplies a repeatable environment-failure example.
Its campaign and replay return `1`, while the shell checks confirm that expected outcome.

## Triage a failure

1. Confirm the requested lane, toolchain, backend, seed, size, and timeout.
2. Compare requested and completed case counts.
3. Check reference validity before candidate results.
4. Read the failed observation's phase, note, process result, and compiler evidence.
5. Preserve the original output and reproduce the bundle in a new directory.
6. Reduce only a failure that the [reducer supports](workflows.md#reduce-a-failed-case).

| Observation | Next action |
| --- | --- |
| `mismatch` with valid references | Replay with the recorded configuration and matching compiler identities. Preserve the differing input and values. |
| `oracle_disagreement` | Inspect the reference and integer-model difference before any candidate attribution. |
| Compiler or execution failure | Read diagnostics and exit status. Distinguish a compiler panic from an ordinary rejection or environment failure. |
| `timeout` | Preserve the deadline and command evidence. Assess cold-build cost before a separate run with a different deadline. |
| `storage_limit` | Inspect limits, usage, free space, and cleanup records. Do not classify the stop as a compiler defect. |
| `unavailable` | Install the requested tool or correct its path. Do not substitute another compiler. |
| `unverified` | Inspect backend-specific markers and daemon readiness. Matching numbers alone cannot establish backend execution. The note then ends with `No evidence proves candidate compiler execution`. |
| Invalid output or harness error | Inspect captured output and the command error before a semantic comparison. |

If the original failure no longer reproduces, retain both reports and their tool identities.
Do not alter the original evidence to force reproduction.
Use the [contribution guide](../CONTRIBUTING.md#report-a-defect) for a defect report.

## Validation and proof reports

| Command family | Main evidence |
| --- | --- |
| `coverage` | LLVM JSON, summary, campaign results, command evidence, and `storage.json` |
| `guided` | `guided.json`, retained corpus, failures, region entries, instrumentation, and timing records |
| `self-test` | `config.json`, `report.json`, source snapshot, compiled probes, and compiler archives |
| `benchmark` | `report.json`, raw samples, workload outcomes, identities, and optional baseline comparison |
| `validate` | `request.json`, `report.json`, tool identities, command archives, and check-specific artifacts |

Use [coverage](coverage.md), [benchmarks](benchmarking.md), and [self-tests](workflows.md#test-compiler-lab-itself) for their complete report contracts.
Validation reports separate finite-model checks, observed executions, imported traces, controls, and family-specific acceptance.
An imported trace establishes checked conformance, not observed execution provenance.

Proof admission needs the exact checker gates, artifact identities, assumptions, and expected rejection controls.
A zero process exit, cached success marker, fingerprint, or matching output cannot replace those gates.
`unknown`, `unsupported`, `unavailable`, incomplete evidence, and resource stops do not establish a proof.
See [compiler validation](validation.md), [formal verification](formal-verification.md), and [proof workflows](proof-workflows.md).

## Current delivery gates

The local `main` branch holds the current delivery.
Code HEAD is `54da36b9 Add the x86-64 candidate runner support`.
The snapshot is 110 commits ahead of `origin/main`.
Six Cairns have an open task.
The open task count is 9.

All other Cairns have a closed task list and a merged implementation.
The open tasks need an external host, a private input, or a paired release measurement.

The local controls pass:
- 18 explicit SIMD tests.
- 6 operation-mask CLI tests and 5 core tests.
- 8 AArch64 target tests. The x86-64 profile stays open.
- The x86-64 guest builds the binary and test harness. `check-linux.sh` stops at `runner-build` with `toolchain_unavailable`. clang-19 cannot resolve the bound linker.
- The Debian aarch64 guest passes the host control, refusal matrix, full control, campaign worker test, and replay.
- 6 packet example tests and 6 contract tests.
- 12 dependency controls and 4 downstream tests.
- 8 bisect tests.
- 7 inventory tests.
- 11 Lattice controls and 4 normalizer tests.
- 7 scalar library controls.
- 11 Octet fact controls and eight facts on both rustc pins.
- The Qwen positive proof passes with 33 controls. The DiffusionGemma negative rejects as malformed assembly.
- A missing checker returns unverified and names the absent tool.
- The pinned Ruler adapter produces two checked wins and one tie.
- A sealed held-out bundle replays the accepted source and one retained failure.
- Thirty matched timing pairs give intervals that exclude one for both positions.
- The amd64 fuzz image passes 1000 runs and replays the wrong result.
- The QEMU target adapter passes 25 of 25 stages on three emulated guests.
- The split default median is 205.930 s, 1.32 GB, and 62.2 MB. The core median is 148.410 s, 929 MB, and 46.0 MB.
- The reconstructed pre-split baseline matches the split default size. The historical baseline does not compile.

The default and core binaries both build.
The core binary passes six lanes and cross-profile replay.
The core binary reduces a masked C failure and keeps its mask.
Both Lattice branches match with 10 events each.
The syntax-only and equation-aware scalar libraries each use 147 holdout bytes.
The no-library baseline uses 241 bytes.

The delivery handoff in `.cairn/handoff.md` records each open Cairn, its local evidence, and its unmet gate.

External inputs remain absent:
- hosted Actions billing for the private repository.
- an x86-64 clang toolchain with a bound linker for the ABI gate.
- third-party custody for the local timing supervisor.
- an interactive developer-tools enable for LLDB.
- the Noble XOR opcode and certificate profile.
- the Mantle source bundle, distinct candidate, and 11.11 GiB free.
- the OCI registry.

The pinned Lattice and scalar producer runs completed here.

## Unavailable external targets

Some requested compiler or hardware targets have no public artifact to pin.
The lab records them as unavailable.
A blog post or a performance claim is not a compiler result.

### Frostbite and Vine-to-ISA

The [Frostbite announcement](https://architectlabs.com/blog/frostbite) claims a new interaction-net ISA and CPU.
Its ISA, simulator, RTL, and FPGA playground were not public at review time.
The target stays unavailable until a public artifact has a content identity.
The [receipt](../validation/frostbite/receipt.json) records the artifact gate.
This record tracks [#266](https://github.com/brittonr/compiler-lab/issues/266).

| Item | Status |
| --- | --- |
| ISA and CPU | Unavailable. No public RTL or simulator. |
| Compiler | Unavailable. No public Frostbite compiler output. |
| Vine source | Pinned in [#171](https://github.com/brittonr/compiler-lab/issues/171) for graph transformations. |
| Performance claims | Unverified. Not pass or fail criteria. |
| Tensix experiment | Not a Tensix inet reducer. #180 stays independent. |

A future run needs a pinned ISA or simulator, a retained Vine or Ivy source, the Frostbite compiler output, and an independent software-net or IVM reference.
The run checks a frozen, terminating subset.
A mismatch is a finding with a replay bundle, not a default result.

The campaign stays opt-in.
It does not change a default backend, #171, #180, or Noble #140.
If a performance comparison runs, it declares the baseline machine, process, area, frequency, energy method, and workload sizes.
The authors' unnamed TCPU is not a silent equivalent.
Held-out and search-set splits are declared before outcomes.
The 1/64 SPLASH-2 sizes are limitations.

### Elixir process-types prototype

The [paper](https://arxiv.org/abs/2611.26563) and the pinned [prototype](https://github.com/castagnag/elixir-process-types/tree/2cda5f21a99f5d6f92004be6da0d498c36fb6add) check actor process types.
The claims and timing figures are the authors'.
The prototype is pinned at `2cda5f21a99f5d6f92004be6da0d498c36fb6add`.
It uses Apache 2.0.
It needs Elixir 1.20.4.

The vendored type work is pinned at `3db494d4039b5786e92167cc18368aa4ba36733f`.
The online playground is not a lab dependency.
The default lab has no Elixir lane.

The host built Elixir 1.20.4 from source with Erlang/OTP 28.
The prototype test suite passes 239 tests and excludes one slow test.
`examples/server_decorated.exs` is accepted.
`examples/server_errors.exs` is rejected with errors on lines 55 through 58.
The [receipt](../validation/elixir_process_types/receipt.json) records the pins,
commands, outputs, and observed results.

The prototype and the vendored work stay out of the default path.
The dependency fetch reports security advisories for the prototype dependencies.
The arm checks types only and never runs the program.
This record tracks [#272](https://github.com/brittonr/compiler-lab/issues/272).

### Physlib and CSLib Lean builds

Two pinned Lean libraries need separate toolchains.
The [Lean library manifest](../validation/lean-libraries/manifest.json) pins Physlib at `56430c6` with Lean `v4.36.0` and Mathlib `v4.36.0`.
The same manifest pins CSLib at `7c95c37` with Lean `v4.37.0-rc1` and Mathlib `v4.37.0-rc1`.
The recorded run used both Lean toolchains through elan.
Physlib built its `Physlib` target with 9785 jobs in 31.7 minutes.
CSLib built its `Cslib` target with 6833 jobs in 14.3 minutes.
Both builds use the pinned Mathlib revisions and the pinned toolchains.
The manifest records the lockfile and toolchain digests, job counts, and wall times.
`validation/lean-libraries/run.py` checks the checkout revisions, lockfile digests, toolchain digests, and recorded build costs.
The [check receipt](../validation/lean-libraries/receipt.json) passes.
`--build` runs `lake build <target>` with the pinned toolchain.
The host now has both pinned toolchains, and a fresh build reports `pass`.
The [build receipt](../validation/lean-libraries/build.json) records the pass.
The [build probe](../validation/lean-libraries/build-probe.json) keeps the earlier missing-toolchain state.
A passing build is not proof admission of any theorem.
The two builds do not share a toolchain.
The arms stay opt-in and out of default lanes.
This record tracks [#274](https://github.com/brittonr/compiler-lab/issues/274) and [#273](https://github.com/brittonr/compiler-lab/issues/273).

### Ternary LLM FPGA write-up

The [post](https://ankitg.me/blog/vibecoding-inference-chip/) reports agent-authored C++ and Verilog for a bit-exact ternary LLM datapath on an AWS F2 FPGA.
The author's token, clock, and "just worked" claims are unverified.
The [placeholder repo](https://github.com/ankitvgupta/fpga-inference) has no commits, no default tree, no license, and no SHA.
The Verilog and C++ sources, the bit-exact contract, and a pinned reference are unavailable.
The artifact gate stops the admission arm.
The lab did not run Verilog, C++, or FPGA admission.
The [receipt](../validation/fpga_inference/receipt.json) records the gate.

A future arm needs the sources, the contract, a pinned reference, and the tool versions.
It would use the existing hardware evidence profiles and the Verilog lane.
A new HLS, Vitis, or Vivado lane is out of scope.
F2 capacity is out of scope.
Serving measurements stay in [Inference Lab #56](https://github.com/OnixResearch/inference-lab/issues/56).
This record tracks [#270](https://github.com/brittonr/compiler-lab/issues/270).

### buildlog reference model

The upstream buildlog artifact is not published.
The issue permits an explicitly named tiny reference model.
[`validation/buildlog/reference.py`](../validation/buildlog/reference.py)
evaluates facts in strata: tool support, cross eligibility, unique selection,
package versions, probes, and a cache key.
The host generator is C. It emits a target C program.
Zig compiles the target for `wasm32-wasi`, and Wasmtime runs it.
The target output and the host reference output are `buildlog:42`.
The [receipt](../validation/buildlog/receipt.json) records the commands,
timings, facts, derivation, and controls.

The controls refuse two eligible tools, two package versions, a stale Zig
probe, and a non-cross host-target inversion.
A substituted target source fails the source hash and the output check.
A missing generated source fails the target compile.
A repeated request is a cache hit. A stale probe is a miss.
A size preference changes the cache key and the flags.
The model does not claim CMake or Meson parity.
The fixture has no such configuration.
The target is Wasm, not a native cross target.
The default lanes stay unchanged.
This record tracks [#258](https://github.com/brittonr/compiler-lab/issues/258).

### Solar certification gate

The lab built the pinned Solar draft pair on aspen1.
Solar `21f005df98eadd1b786f8bfaaabd3fd2c593ab8e` built an ELF in 39s.
The solidity-lean checkout is at
`334d1d924f8f6c29ac827fd81d1cc739721b479a`, the revision named by the driver pin.
Its `lake build` completed 2502 jobs with Lean 4.35.0 and Mathlib `56a0058`.
The pinned revisions have no `scripts/certify`, `tools/certify`, or `counter.sol`.
The `b0196e9` solidity-lean head also has no certify script.
No contract compile, Lean kernel check, `CERTIFIED` line, `CHECKED` line, or
negative control ran.
The Linux host passes the driver's ELF identity check.
A driver source is required for the remaining steps.
The [receipt](../validation/solar/receipt.json) records the pins, host, and
missing inputs.
This record tracks [#267](https://github.com/brittonr/compiler-lab/issues/267).

### DeCompCert upstream gate

The DeCompCert paper's data-availability statement names an anonymized artifact.
The statement gives no URL, tag, or commit.
Rocq 9.1.1 and OCaml 5.4.1 are present.
No CompCert or DeCompCert source is present.
No function, binary, or proof run started.
The [receipt](../validation/decompcert/receipt.json) records the missing pins
and checks.
This record tracks [#257](https://github.com/brittonr/compiler-lab/issues/257).

### Rust atomics litmus observations

The opt-in arm runs four Rust atomics fixtures.
The fixtures are message passing, store buffering, load buffering, and a
data-race control.
Stable rustc, nightly LLVM, and Cranelift run 2000 trials per fixture.
Miri runs three seeds per fixture.
Herd7 is a source build at 7.58+1, revision `1ae5954`.
The build used OCaml 5.4.1, dune 3.21.1, and menhir 20260203.
The full `make all` target fails on `mcat2config` because the `logs` library is absent.
The herd7 binary uses the local libdir.
It reads C11 transcriptions of the same patterns and the data-race control.
The [receipt](../validation/litmus/receipt.json) records the tools, hashes,
counts, seeds, commands, and error tails.

| Fixture | Stable rustc | Nightly LLVM | Cranelift |
| --- | --- | --- | --- |
| Message passing | `42` x 2000 | `42` x 2000 | `42` x 2000 |
| Store buffering | `01` x 1659, `10` x 322, `00` x 18, `11` x 1 | `01` x 1525, `10` x 466, `00` x 8, `11` x 1 | `01` x 1616, `10` x 366, `11` x 18 |
| Load buffering | `01` x 1654, `10` x 335, `00` x 11 | `01` x 1566, `10` x 428, `00` x 6 | `01` x 1568, `10` x 375, `00` x 57 |
| Data-race control | completed x 2000 | completed x 2000 | completed x 2000 |

| Fixture | Miri seeds | Herd7 |
| --- | --- | --- |
| Message passing | `42` x 3 | `Never` |
| Store buffering | `00` x 3 | `Sometimes` |
| Load buffering | `01`, `00`, `00` | `Sometimes` |
| Data-race control | failed x 3 | `Never`, `*undef*` |

The store-buffering `11` outcome appeared in all three compiled arms.
Herd7 admits the `11` outcome, so it is not an anomaly.
Miri completed the three atomics fixtures without a data race.
Miri rejected the data-race control on all three seeds.
Herd7 reported the message-passing forbidden outcome as `Never`.
It reported the store and load buffering outcomes as `Sometimes`.
It flagged the data-race control as undefined.
Herd7 checks a C11 transcription, not the compiled Rust atomics.
Cranelift is a codegen backend, not a model checker.
The GenMC source clone at `fab5bba` built with the Nix LLVM 21.1.7.
The binary reports GenMC v0.20.0 and LLVM 21.1.7.
The litmus lane ran on aspen1 with GenMC, Miri, and cranelift.
The Miri seeds report `[1, 1, 1]`.
The cranelift arm reports the store-buffering 11 anomaly.
The outcome is partial: the herd7 arm is absent.
The [litmus receipt](../validation/litmus/receipt.json) records the run.
The host has no Docker runtime.
The Docker path stays unused.
The compiled-arm counts are host samples, not a weak-memory proof.
The default lanes stay unchanged.
This record tracks [#263](https://github.com/brittonr/compiler-lab/issues/263).

### CompCert trusted-base guard

[`validation/compcert/trusted-base.py`](../validation/compcert/trusted-base.py)
hashes the C semantics, the memory model, the AArch64 and x86 assembly
semantics, and the target printers.
The stock checkout at `2685140` records aggregate
`3b00c3ee33ab61d9ab2f45b3d2432353488c0747131f320852d54f5e4ccd691f`.
The [receipt](../validation/compcert/receipt.json) records every file hash.
A mutated `common/Memory.v` changes the digest and names the changed file.
The stock compiler built with `./configure aarch64-macos` and `make -j4` in 145 s.
The [demo](../validation/compcert/demo.c) prints `45` under stock CompCert and gcc -O2.
The CompCert object links against `runtime/libcompcert.a`.
The public faster fork is pinned at `47733d5` from `aananthv/CompCert`.
It built for `aarch64-macos` and printed the same `45`.
The [faster diff](../validation/compcert/faster-diff.json) names three trusted files:
`common/Memory.v`, `x86/Asm.v`, and `x86/TargetPrinter.ml`.
The trusted base therefore differs from stock CompCert.
The stock, faster, and gcc outputs match on `fib 35` and `nbody 2000000`.
Five sequential trials gave these medians:

| Program | Stock CompCert | Faster CompCert | gcc -O2 |
| --- | ---: | ---: | ---: |
| `fib 35` | 24.9 ms | 16.9 ms | 19.0 ms |
| `nbody 2000000` | 80.8 ms | 114.2 ms | 128.3 ms |

The nbody samples vary, and the trials are not interleaved.
The timings are host samples, not a speed claim.
The guard is default off.
A matching digest is not a proof of the trusted definitions.
The default lanes stay unchanged.
This record tracks [#259](https://github.com/brittonr/compiler-lab/issues/259).

### Soteria bundle gate

The public `cargo-soteria` 0.2.1 installs from `sunshowers/cargo-soteria`.
The host changed its setup owner from `soteria-tools` to `N1ark`.
The nightly bundle from `N1ark/soteria` installs at `~/.soteria/0.2.1`.
The host rewrote the bundle's Homebrew GMP path to the Nix GMP.
The iddqd harness is pinned at `a794b0a`.
The nextest Soteria profile built the library ULLBC.
The test-target ULLBC failed with `No entry points found`.
Removing the `cfg(soteria)` gate in a copy did not change that result.
No ordered-map obligation was evaluated.
The [receipt](../validation/soteria/receipt.json) records the bundle, patch,
command, and failure.
This record tracks [#252](https://github.com/brittonr/compiler-lab/issues/252).

### Verus-TLA temporal pilot

The default-off arm verifies the public `anvil-verifier/verus-tla` crate.
The crate is pinned at `3390e18`.
Verus `0.2026.11.02.8bf68ee` and vstd `8bf68ee` are pinned together.
The library check reports 2159 vstd obligations and 141 library obligations, with zero errors.
The `mutex_example` check reports two verified obligations and zero errors.
That example proves a temporal liveness property.
The [repair liveness](../validation/tla-verus/RepairLiveness.rs) check reports two verified obligations and zero errors.
It proves `EventuallyDecides` for the repair acceptance phase skeleton.
The skeleton relaxes the transition relation to any non-complete successor.
The actual `RepairAcceptance.Next` is a subset of that relation.
The [cache liveness](../validation/tla-verus/CacheLiveness.rs) check reports six verified obligations and zero errors.
It proves `EventuallyReports` for the cache phase, request, and restart projection.
The full cache fields project onto that state.
The Dive arm checks the full cache and repair models separately.
The [receipt](../validation/tla-verus/receipt.json) records the pins, commands, and counts.
The default lanes stay unchanged.
This record tracks [#264](https://github.com/brittonr/compiler-lab/issues/264).

### TensorLean upstream gate

The pinned TensorLean tree at `fbab339` contains `README.md` and `assets`.
The current head at `3e83208` has the same shape.
No release, paper, PTX semantics, specifications, or Lean proofs are public.
No replay ran.
The [receipt](../validation/tensorlean/receipt.json) records the gate.
This record tracks [#269](https://github.com/brittonr/compiler-lab/issues/269).

### K framework gate

No K framework binary or package is available.
No executable semantics or proof kit was pinned.
No HumanEval-style task was attempted.
The [receipt](../validation/kframework/receipt.json) records the gate.
This record tracks [#260](https://github.com/brittonr/compiler-lab/issues/260).

### x4c P4-to-Rust gate

No x4c binary is available.
No frozen P4 source was selected.
No P4-to-Rust output ran.
The [receipt](../validation/x4c/receipt.json) records the gate.
This record tracks [#251](https://github.com/brittonr/compiler-lab/issues/251).

### RTL reconstruction gate

The decoder path ran: `synth_ice40` -> `nextpnr-ice40` -> `icepack` -> `iceunpack` -> `icebox_vlog` on the softfpga `full_adder_1bit` design.
The decoded `chip` ports stay unconstrained, so the reference equivalence did not run.
No LLM model is available, so no reconstruction ran.
The [receipt](../validation/rtl_reconstruction/receipt.json) records the decoder pass and the blocked reconstruction.
This record tracks [#247](https://github.com/brittonr/compiler-lab/issues/247).

### eBPF runner gate

Clang can emit BPF.
A pinned ubpf interpreter and its arm64 JIT both return 42 for the frozen `ctx[0] + ctx[1]` program on the input `[20, 22]`.
No llvmbpf JIT or AOT runner is present, so the AOT differential did not run.
No eBPF diagnostic repair comparison ran: the host is Darwin arm64, which has no kernel verifier, and Nixpkgs has no `bpfix` package.
The [receipt](../validation/ebpf/receipt.json) records the gate.
This record tracks [#249](https://github.com/brittonr/compiler-lab/issues/249) and [#248](https://github.com/brittonr/compiler-lab/issues/248).

### LEAF runtime gate

No `leafc` binary or Nix package is available.
Issue #197 remains open, so the effect facts are incomplete.
No instrumented or ordinary execution ran.
The [receipt](../validation/leaf/receipt.json) records the gate.
This record tracks [#240](https://github.com/brittonr/compiler-lab/issues/240).

### Cryptol contract gate

No SAW or Cryptol binary or Nix package is available on `aarch64-darwin`.
No MIR JSON or bitcode contract ran.
The [receipt](../validation/cryptol/receipt.json) records the gate.
This record tracks [#239](https://github.com/brittonr/compiler-lab/issues/239).

### TT-MLIR P150 gate

No TT-MLIR toolchain or `ttrt` binary is available.
No P150 device is attached.
No graph compiled or compared.
The [receipt](../validation/tt_mlir/receipt.json) records the gate.
This record tracks [#233](https://github.com/brittonr/compiler-lab/issues/233).

### TT-Lang P150 gate

No TT-Lang or `tt-lang-sim` binary is available.
No `tt-emule` build exists, and no P150 device is attached.
No kernel ran at any of the five stages.
The [receipt](../validation/tt_lang/receipt.json) records the gate.
This record tracks [#232](https://github.com/brittonr/compiler-lab/issues/232).

### OpenShell containment gate

No `openshell-prover` binary or Nix package is available.
Z3 is available through the Verus closure.
No containment or native-matcher corpus ran.
The [receipt](../validation/openshell/receipt.json) records the gate.
This record tracks [#231](https://github.com/brittonr/compiler-lab/issues/231).

### CUDA frontend gate

No CUDA toolkit or nvcc is available.
No SM120 or SM121 device is attached.
No CUDA C++ control, Rust frontend, or TileIR kernel compiled or ran.
The [receipt](../validation/cuda_frontends/receipt.json) records the gate.
This record tracks [#230](https://github.com/brittonr/compiler-lab/issues/230).

### Noble graph gate

No Noble toolchain or graph artifact is available.
No transition, control update, or cost trace ran.
The [receipt](../validation/noble/receipt.json) records the gate.
This record tracks [#227](https://github.com/brittonr/compiler-lab/issues/227).

### MLIRBench gate

MLIR 21.1.8 provides `mlir-opt` and `mlir-runner`, and the small `linalg.add` fixture generalizes to `linalg.generic`.
The IREE runtime is absent, and the MLIRBench dataset was not downloaded.
No complete compile and execution comparison exists.
The [receipt](../validation/mlirbench/receipt.json) records the partial lane.
This record tracks [#212](https://github.com/brittonr/compiler-lab/issues/212).

### GPU spatial pipeline gate

No CUDA driver or device is available on the host.
No SM partition, stream baseline, or spatial pipeline ran.
The [receipt](../validation/gpu_spatial/receipt.json) records the gate.
This record tracks [#213](https://github.com/brittonr/compiler-lab/issues/213).

### Fidget JIT gate

No Fidget tool or crate is available.
The conformance campaign in #209 is open.
No evaluator or concurrency profile ran.
The [receipt](../validation/fidget/receipt.json) records the gate.
This record tracks [#210](https://github.com/brittonr/compiler-lab/issues/210).

### Fidget differential gate

No Fidget tool or crate is available.
No float expression reference is admitted.
No domain-specialized expression campaign ran.
The [receipt](../validation/fidget_differential/receipt.json) records the gate.
This record tracks [#209](https://github.com/brittonr/compiler-lab/issues/209).

### RAPx proposal gate

No RAPx binary or Nix-managed worker is available.
The #196 compiler-facts extractor exists, but no finding was mapped.
No analysis proposal or independent replay ran.
The [receipt](../validation/rapx/receipt.json) records the gate.
This record tracks [#208](https://github.com/brittonr/compiler-lab/issues/208).

### a-mir-formality gate

No `a-mir-formality` model or Nix-managed worker is available.
The compiler-mode runner from #200 is not wired for this comparison.
No trait or normalization case ran on either side.
The [receipt](../validation/formality/receipt.json) records the gate.
This record tracks [#207](https://github.com/brittonr/compiler-lab/issues/207).

### Flux refinement gate

No Flux, `cargo-flux`, or liquid-fixpoint toolchain is available.
No refinement contract or target manifest ran.
The exit code is not treated as verification evidence.
The [receipt](../validation/flux/receipt.json) records the gate.
This record tracks [#206](https://github.com/brittonr/compiler-lab/issues/206).

### Effect normal-form gate

Issue #194 owns the extraction semantics, and it remains open.
No finite rule catalog or normal-form checker ran.
The [receipt](../validation/effect_normal_form/receipt.json) records the gate.
This record tracks [#195](https://github.com/brittonr/compiler-lab/issues/195).

### Effect extraction gate

No sequential request/reply profile exists.
No extraction proof or trace ran.
The #197 compiler facts exist, but no effect-extraction proof consumes them.
The [receipt](../validation/effect_extraction/receipt.json) records the gate.
This record tracks [#194](https://github.com/brittonr/compiler-lab/issues/194).

### Sample-PGO gate

The pinned toolchain is Rust 1.99.0, and the lane needs the 1.100 stable `-Cprofile-sample-use`.
The host is Darwin arm64, and the lane starts on x86_64 Linux.
No profile was collected, converted, or used.
The [receipt](../validation/sample_pgo/receipt.json) records the gate.
This record tracks [#193](https://github.com/brittonr/compiler-lab/issues/193).

### Relax adapter gate

No Relax host or pinned library is available.
No generated case ran through Relax.
No backend-use evidence exists.
The [receipt](../validation/relax/receipt.json) records the gate.
This record tracks [#188](https://github.com/brittonr/compiler-lab/issues/188).

### Relax live session gate

No Relax host exists, so no live source update or checker verdict ran.
No persistent session or memory measurement ran.
The #188 adapter gate blocks both lanes.
The [receipt](../validation/relax_live/receipt.json) records the gate.
This record tracks [#189](https://github.com/brittonr/compiler-lab/issues/189) and [#190](https://github.com/brittonr/compiler-lab/issues/190).

### Protocol correspondence gate

No Trellis global or local protocol artifact is available.
No Choregraph conversion artifact is available.
No Lattice cohort or consumer execution ran.
The [receipt](../validation/protocol_correspondence/receipt.json) records the gate.
This record tracks [#187](https://github.com/brittonr/compiler-lab/issues/187).

### Fil-C gate

No Fil-C toolchain is available.
No scalar C case ran.
The distinct trap outcome is not implemented.
The [receipt](../validation/filc/receipt.json) records the gate.
This record tracks [#173](https://github.com/brittonr/compiler-lab/issues/173).

### IVM benchmark gate

No IVM or Vine runtime is available.
No retained Vine source ran.
No work, depth, allocation, or CPU scaling measurement exists.
The [receipt](../validation/ivm/receipt.json) records the gate.
This record tracks [#172](https://github.com/brittonr/compiler-lab/issues/172).

### Lambda sharing gate

No pinned net runtime is available.
No capture-avoiding substitution reference ran.
No closure call-by-value or memoized call-by-need evaluator ran.
The [receipt](../validation/lambda_sharing/receipt.json) records the gate.
This record tracks [#181](https://github.com/brittonr/compiler-lab/issues/181).

### Interaction-net gate

No pure-I64 net runtime is available.
No net-to-LLVM specialization, CIRCT net lowering, or RTL reducer ran.
No P150 device is attached.
The [receipt](../validation/interaction_nets/receipt.json) records the shared gate.
This record tracks [#177](https://github.com/brittonr/compiler-lab/issues/177), [#178](https://github.com/brittonr/compiler-lab/issues/178), [#179](https://github.com/brittonr/compiler-lab/issues/179), and [#180](https://github.com/brittonr/compiler-lab/issues/180).

### Vine-to-Ivy gate

No Vine or Ivy toolchain is available.
No retained net artifact exists.
No U64 differential ran.
The [receipt](../validation/vine_ivy/receipt.json) records the gate.
This record tracks [#168](https://github.com/brittonr/compiler-lab/issues/168).

### Runtime fuzz harness gate

No runtime fuzz harness or manifest exists.
The source-fuzz campaigns stay compile-only.
No property ran against a retained executable.
The [receipt](../validation/runtime_fuzz/receipt.json) records the gate.
This record tracks [#164](https://github.com/brittonr/compiler-lab/issues/164).

### Binary ELF pair gate

The binary-proof lane covers the 132-byte exit0 image, not a plain/instrumented RISC-V pair.
No plain static RISC-V ELF or UBSan-instrumented ELF exists.
No pair proposition is kernel-checked.
The [receipt](../validation/binary_elf/receipt.json) records the gate.
This record tracks [#166](https://github.com/brittonr/compiler-lab/issues/166).

### Binary proof claims gate

The binary-proof lane stays on the 132-byte exit0 fixture.
No caller-owned task/statement manifest exists.
No nontrivial Rocq/LPS process claim ran.
The [receipt](../validation/binary_proof_claims/receipt.json) records the gate.
This record tracks [#165](https://github.com/brittonr/compiler-lab/issues/165).

### Lean project admission gate

No caller-owned challenge or solution module exists.
No elaborated-constant or dependency comparison ran.
No hole inventory or axiom audit ran.
The [receipt](../validation/lean_project/receipt.json) records the gate.
This record tracks [#160](https://github.com/brittonr/compiler-lab/issues/160).

### Counterexample corpus gate

The existing memory counterexample covers one event condition, not a functional corpus.
No signed-shift or changed-return mutant exists.
No freshly checked theorem negates the original property on an exact mutant.
The [receipt](../validation/counterexample_corpus/receipt.json) records the gate.
This record tracks [#161](https://github.com/brittonr/compiler-lab/issues/161).

### AArch64 ELF process gate

No pinned AArch64 process-semantics closure is available.
No tiny static AArch64 ELF with the read/write/exit bundle exists.
No whole-process outcome theorem is kernel-checked.
The [receipt](../validation/aarch64_elf/receipt.json) records the gate.
This record tracks [#162](https://github.com/brittonr/compiler-lab/issues/162).

### IVM parallel error gate

No Vine runtime is available.
No parallel error-preservation reproducer ran.
No worker or breadth-first scheduler control ran.
The [receipt](../validation/ivm_parallel/receipt.json) records the gate.
This record tracks [#169](https://github.com/brittonr/compiler-lab/issues/169).

### Vine effect algebra gate

No Vine source or serialized VIR fragment is available.
No Lean formalization of the effect algebra ran.
No retained Vine-to-IVM graph transformation trace exists.
The [receipt](../validation/vine_effect/receipt.json) records the shared gate.
This record tracks [#170](https://github.com/brittonr/compiler-lab/issues/170) and [#171](https://github.com/brittonr/compiler-lab/issues/171).

### Serc bytecode gate

No Python emission of the scalar case language exists.
No Serc revision or binary is available.
No `.pyc` byte comparison or execution ran.
The [receipt](../validation/serc/receipt.json) records the gate.
This record tracks [#159](https://github.com/brittonr/compiler-lab/issues/159).

### Owi integration gate

No Owi toolchain, solver, or runtime closure is available.
No retained Wasm vector ran through Owi.
No symbolic result or witness replay ran.
The [receipt](../validation/owi/receipt.json) records the shared gate.
This record tracks [#146](https://github.com/brittonr/compiler-lab/issues/146), [#147](https://github.com/brittonr/compiler-lab/issues/147), [#148](https://github.com/brittonr/compiler-lab/issues/148), [#149](https://github.com/brittonr/compiler-lab/issues/149), [#150](https://github.com/brittonr/compiler-lab/issues/150), and [#158](https://github.com/brittonr/compiler-lab/issues/158).

### Owi facts gate

No Owi toolchain is available.
No abstract invariant or division fact was imported.
No search or worker benchmark ran.
No counterexample feedback campaign ran.
The [receipt](../validation/owi_facts/receipt.json) records the shared gate.
This record tracks [#155](https://github.com/brittonr/compiler-lab/issues/155), [#156](https://github.com/brittonr/compiler-lab/issues/156), and [#157](https://github.com/brittonr/compiler-lab/issues/157).

### Owi campaign gate

No Owi toolchain is available.
No E-ACSL clause audit ran.
No C or Rust kernel campaign ran.
No memory-contract or pure-integer pair check ran.
The [receipt](../validation/owi_campaigns/receipt.json) records the shared gate.
This record tracks [#151](https://github.com/brittonr/compiler-lab/issues/151), [#152](https://github.com/brittonr/compiler-lab/issues/152), [#153](https://github.com/brittonr/compiler-lab/issues/153), and [#154](https://github.com/brittonr/compiler-lab/issues/154).

### Stack milestone gate

No typed-stack lowering or CLIF/Wasm comparison ran.
No structured stack-block or quotation proof ran.
No resource-aware stack memory profile ran.
No kernel-checked rewrite library ran.
The [receipt](../validation/stack_milestones/receipt.json) records the shared gate.
This record tracks [#139](https://github.com/brittonr/compiler-lab/issues/139), [#140](https://github.com/brittonr/compiler-lab/issues/140), [#141](https://github.com/brittonr/compiler-lab/issues/141), and [#142](https://github.com/brittonr/compiler-lab/issues/142).

### Bit-vector certificate gate

No finite bit-vector formula profile exists.
No checked formula-to-CNF bridge ran.
No LRAT certificate or Lean kernel check ran.
The [receipt](../validation/bitvec_certificate/receipt.json) records the gate.
This record tracks [#136](https://github.com/brittonr/compiler-lab/issues/136).

### Proof milestone gate

No typed concatenative core or HOL correspondence theorem ran.
No claim composition or instruction-bound theorem ran.
No ISA trace noninterference proof ran.
No unbounded FIFO or ready/valid induction proof ran.
The [receipt](../validation/proof_milestones/receipt.json) records the shared gate.
This record tracks [#131](https://github.com/brittonr/compiler-lab/issues/131), [#132](https://github.com/brittonr/compiler-lab/issues/132), [#133](https://github.com/brittonr/compiler-lab/issues/133), [#134](https://github.com/brittonr/compiler-lab/issues/134), [#135](https://github.com/brittonr/compiler-lab/issues/135), [#137](https://github.com/brittonr/compiler-lab/issues/137), and [#138](https://github.com/brittonr/compiler-lab/issues/138).

### Modular proof gate

No all-input Aeneas Lean model contract ran.
No retained LLBC-to-Lean correspondence ran.
No caller/callee contract composition ran.
No linked-byte ABI boundary proof ran.
The [receipt](../validation/modular_proof/receipt.json) records the shared gate.
This record tracks [#127](https://github.com/brittonr/compiler-lab/issues/127), [#128](https://github.com/brittonr/compiler-lab/issues/128), [#129](https://github.com/brittonr/compiler-lab/issues/129), and [#130](https://github.com/brittonr/compiler-lab/issues/130).

### Inverse dataset gate

The dataset format has no explicit inverse task direction.
No information-budget field exists.
No recovered C or IR was scored.
The [receipt](../validation/inverse_dataset/receipt.json) records the gate.
This record tracks [#123](https://github.com/brittonr/compiler-lab/issues/123).

### AArch64 ELF import gate

No selected-function import profile exists.
No static fully linked AArch64 ELF was admitted.
No code, data, and ABI manifest ran.
The [receipt](../validation/elf_import/receipt.json) records the gate.
This record tracks [#119](https://github.com/brittonr/compiler-lab/issues/119).

### Binary reconstruction gate

No pinned Ghidra provider is available.
No retained machine function was lifted to LLVM IR.
No decompile-to-recompile round trip ran.
No C-to-Rust translation campaign ran.
The [receipt](../validation/binary_reconstruction/receipt.json) records the shared gate.
This record tracks [#115](https://github.com/brittonr/compiler-lab/issues/115), [#116](https://github.com/brittonr/compiler-lab/issues/116), [#117](https://github.com/brittonr/compiler-lab/issues/117), [#120](https://github.com/brittonr/compiler-lab/issues/120), [#121](https://github.com/brittonr/compiler-lab/issues/121), and [#122](https://github.com/brittonr/compiler-lab/issues/122).

### Array contract gate

No fixed-shape I32 array lowering profile exists.
No reduction, scan, or gather contract ran.
No Futhark library or device workload ran.
No memory-capacity or energy measurement exists.
The [receipt](../validation/array_contracts/receipt.json) records the shared gate.
This record tracks [#101](https://github.com/brittonr/compiler-lab/issues/101), [#102](https://github.com/brittonr/compiler-lab/issues/102), [#105](https://github.com/brittonr/compiler-lab/issues/105), [#106](https://github.com/brittonr/compiler-lab/issues/106), and [#107](https://github.com/brittonr/compiler-lab/issues/107).

### Futhark gate

No Futhark compiler or runtime is available.
No I32 array backend or pass experiment ran.
No autotuning or persistent-call measurement ran.
No derivative or floating-point campaign ran.
The [receipt](../validation/futhark/receipt.json) records the shared gate.
This record tracks [#93](https://github.com/brittonr/compiler-lab/issues/93), [#94](https://github.com/brittonr/compiler-lab/issues/94), [#95](https://github.com/brittonr/compiler-lab/issues/95), [#96](https://github.com/brittonr/compiler-lab/issues/96), [#97](https://github.com/brittonr/compiler-lab/issues/97), and [#98](https://github.com/brittonr/compiler-lab/issues/98).

### Target runner gate

No frozen-contract target runner exists.
No CUDA device or RVFI harness is available.
No Aristotle or Futhark server adapter is available.
No hardware Pareto comparison ran.
The [receipt](../validation/target_runners/receipt.json) records the shared gate.
This record tracks [#87](https://github.com/brittonr/compiler-lab/issues/87), [#88](https://github.com/brittonr/compiler-lab/issues/88), [#89](https://github.com/brittonr/compiler-lab/issues/89), [#90](https://github.com/brittonr/compiler-lab/issues/90), [#91](https://github.com/brittonr/compiler-lab/issues/91), and [#92](https://github.com/brittonr/compiler-lab/issues/92).

### Proof consumer gate

No family-specific proof consumer exists.
No specification-quality or vacuity workflow ran.
No all-input Verus/HOL correspondence ran.
No buffer or loop proof generalization ran.
No tensor conformance campaign ran.
The [receipt](../validation/proof_consumers/receipt.json) records the shared gate.
This record tracks [#73](https://github.com/brittonr/compiler-lab/issues/73), [#77](https://github.com/brittonr/compiler-lab/issues/77), [#78](https://github.com/brittonr/compiler-lab/issues/78), [#79](https://github.com/brittonr/compiler-lab/issues/79), [#80](https://github.com/brittonr/compiler-lab/issues/80), and [#86](https://github.com/brittonr/compiler-lab/issues/86).

### Release infrastructure gate

No Actions failure with an assigned runner ran.
No native AArch64 Linux isolation profile ran.
No all-input evaluator to HOL correspondence ran.
No Sail artifact beyond the 52-byte fixture ran.
No bounded artifact-proof PR run exists.
The [receipt](../validation/release_infra/receipt.json) records the shared gate.
This record tracks [#59](https://github.com/brittonr/compiler-lab/issues/59), [#63](https://github.com/brittonr/compiler-lab/issues/63), [#65](https://github.com/brittonr/compiler-lab/issues/65), [#66](https://github.com/brittonr/compiler-lab/issues/66), [#71](https://github.com/brittonr/compiler-lab/issues/71), and [#72](https://github.com/brittonr/compiler-lab/issues/72).

### DiffusionGemma gate

No DiffusionGemma checkpoint, tokenizer, or adapter is available.
No held-out corpus run exists.
No AArch64 assembly artifact was checked.
Training and weights stay outside compiler-lab.
The [receipt](../validation/diffusiongemma/receipt.json) records the gate.
This record tracks [#31](https://github.com/brittonr/compiler-lab/issues/31).

### Matrix spacing gate

No qualified TPU, CUDA, or P150 backend is available.
No frozen matrix kernel ran.
No spacing or interleaving schedule ran.
The [receipt](../validation/matrix_spacing/receipt.json) records the gate.
The decision is NO-GO. No run exists to replay.
This record tracks [#254](https://github.com/brittonr/compiler-lab/issues/254).

### Artifacts awaiting tools

The following issues keep their pins in the issue text.
The Kamot Lean arm ran; the remaining arms wait on the named tool or release.

| Issue | Artifact | Gate |
| --- | --- | --- |
| [#269](https://github.com/brittonr/compiler-lab/issues/269) | TensorLean proofs | Pinned tree has README and assets only; no release, paper, or proofs |
| [#267](https://github.com/brittonr/compiler-lab/issues/267) | Solar certified translation | Solar and solidity-lean build on Linux; the pinned revisions lack the certify driver |
| [#252](https://github.com/brittonr/compiler-lab/issues/252) | Soteria invariants | Nightly bundle installs; iddqd test target finds no entry points |
| [#255](https://github.com/brittonr/compiler-lab/issues/255) | Goose comparison | Compiler built; CSR and checkfree controls pass; decision INCONCLUSIVE |
| [#264](https://github.com/brittonr/compiler-lab/issues/264) | TLA-Verus pilot | Mutex, repair, and cache projection liveness verify |
| [#271](https://github.com/brittonr/compiler-lab/issues/271) | rules_rs adapter | Adapter added; manual build passes; fetch blocked by @llvm |
| [#260](https://github.com/brittonr/compiler-lab/issues/260) | K-semantics workflows | No K framework; gate recorded |
| [#259](https://github.com/brittonr/compiler-lab/issues/259) | CompCert qualification | Stock and faster demo match; faster trusted base differs |
| [#257](https://github.com/brittonr/compiler-lab/issues/257) | DeCompCert validator | Artifact anonymized; no public source or checker pin |
| [#258](https://github.com/brittonr/compiler-lab/issues/258) | buildlog provenance | Upstream artifact unpublished; tiny reference model passes |
| [#251](https://github.com/brittonr/compiler-lab/issues/251) | P4-to-Rust | No x4c; gate recorded |
| [#247](https://github.com/brittonr/compiler-lab/issues/247) | RTL reconstruction | No FPGA netlist or model; gate recorded |
| [#263](https://github.com/brittonr/compiler-lab/issues/263) | Weak-memory litmus | Miri, herd7, rustc, and Cranelift; GenMC build blocked |
| [#254](https://github.com/brittonr/compiler-lab/issues/254) | Matrix spacing experiment | No qualified backend; gate recorded |
| [#249](https://github.com/brittonr/compiler-lab/issues/249), [#248](https://github.com/brittonr/compiler-lab/issues/248) | eBPF lanes | Clang BPF present; no runner; gate recorded |

These gates stay separate from the record of completed runs.
The completed JSON Schema, SQL-to-Rust, hermetic LLVM, Kamot, and JVM backend checks have separate sections.
A later tool install does not turn a no-run entry into a result.
The issue text keeps the exact pins, contracts, and acceptance criteria.
The default lanes stay unchanged.

### Blocked gate inventory

The validation receipts record 56 blocked gates.
No blocked gate has its primary tool on the local host.
The `limitations` field of each receipt keeps the exact missing input.

| Primary blocker | Count |
| --- | --- |
| External artifact or source | 22 |
| Tool or service | 24 |
| Device or runner | 7 |
| Platform or toolchain | 2 |
| Open upstream dependency | 1 |

Some gates name more than one blocker.
The table counts the first missing input.
A gate needs its own artifact, device, or upstream fix before it can run.

### Kamot artifact replay

The [Zenodo v1 record](https://doi.org/10.5281/zenodo.24193629) and the [receipt](../validation/kamot/receipt.json) pin the artifact and the toolchains.
The zip MD5 is `260182e4ca8d838ac19bc37691720476` and the SHA-256 is `ef025bfbc08f6ed6cd275c2b44e3432f8ecf50dab094280f8b4d3cad0de42d16`.
The Lean 4.35 mechanisation rebuilt in 7.3 s with 25 jobs and no `sorry`.
The standard axioms are `propext`, `Classical.choice`, and `Quot.sound`.
The receipt names compiler-lab `6afeb3f`.

The quick artifact suite passes 28 checks and skips five benchmark steps.
The OCaml compiler builds with dune 3.21.1, and GHC 9.12.3 typechecks the generated Haskell.
The artifact declares GHC 9.12.1. The measured patch release is newer.
The external Cabal baselines and the timing steps did not run.
The authors' timing, prefetching, and unmechanised limits stay their claims.
This record tracks [#268](https://github.com/brittonr/compiler-lab/issues/268).

### Solar certified-translation receipt

The [receipt](../validation/solar/receipt.json) pins solar `21f005d` and the solidity-lean driver `334d1d9`.
The driver pin file names `334d1d9`; the open PR head is `b0196e9`.
The aspen1 host has Lean 4.35, Rust 1.99.0, and solc 0.8.33.
The solidity-lean build completed 2502 jobs.
The pinned revisions have no `scripts/certify`, `tools/certify`, or `counter.sol`.
The certify driver did not run.
The receipt records the missing driver inputs.

The author's `CERTIFIED` labels, packed-encoding limits, lakefile limits, and timings are not gates.
This record tracks [#267](https://github.com/brittonr/compiler-lab/issues/267).

### JVM codegen backend receipt

The [receipt](../validation/jvm/receipt.json) pins `rustc_codegen_jvm` at `67e89c1` under MIT.
The backend pins `nightly-2026-10-23` and `rustc-dev`.
The host installed that nightly and built the backend.
The hello-world program and all ten default conformance fixtures print the same output on native and JVM.
A default-off `validate jvm` lane now runs the same corpus and passes.
The lane binds the backend dylib, `cargo-jvm`, and runtime jar around the run.
The cross-crate fixture runs through a two-crate path dependency.
The retained aggregate jar has 14,198 class files.
The backend dylib from the manual build has digest `b39aa0e41b7c587cbf88a5c10f5d0978720415a91935638842bc650fe4558b6f`.
The lane run records its own run-time digests.
A later backend rebuild can change the files.

The faster-compile claim stays the author's.
This record tracks [#265](https://github.com/brittonr/compiler-lab/issues/265).

### TensorLean release gate

The [receipt](../validation/tensorlean/receipt.json) pins TensorLean `fbab339` and records the current HEAD `3e83208`.
Both trees hold only `README.md` and assets.
No license file is present.
The paper, PTX semantics, specifications, and proofs are absent.
The replay did not start.

The authors' 149-instance totals and timings stay their claims.
The issue stays blocked on missing artifacts; #143, #217, and #230 stay unchanged.
This record tracks [#269](https://github.com/brittonr/compiler-lab/issues/269).

### Matrix spacing capability gate

The [receipt](../validation/matrix-spacing/receipt.json) records the host and the absent backends.
The host has an Apple M4 GPU and no TPU, CUDA device, or P150 worker.
The experiment did not run.
The receipt records the capability limit.

The authors' 25.9% and 26.4% figures and the NEX model results stay their claims.
The power-shaping reference does not verify the speedup.
The issue stays blocked on a qualified backend; #89, #203, and #229 stay separate.
This record tracks [#254](https://github.com/brittonr/compiler-lab/issues/254).

### Goose comparison gate

The [receipt](../validation/goose/receipt.json) pins Goose at `a5ab89f` under Apache 2.0.
The host has Go 1.26.4, Rocq 9.1.1, Clang 21.1.8, GCC, CMake 4.1.2, and Ninja.
The pinned Goose compiler builds with CMake and Clang.
The tour sample runs in-process and builds a native executable.
A retained CSR probe at seed 7 matches `30900000000:12` for C, Rust, and Goose.
The C and Rust builds fold the static traversal, so the timing does not compare schedulers.
The runtime-input probe reads `csr_input.txt` and matches `29700000000:12`.
Five interleaved trials give these descriptive medians:

| Implementation | Median (ms) | Peak RSS (MiB) | Binary (bytes) |
| --- | ---: | ---: | ---: |
| C | 358 | 1.39 | 33840 |
| Rust | 360 | 1.61 | 555264 |
| Goose | 444 | 1.56 | 110528 |

Five paired trials give overlapping ranges on both graphs.
The frozen criterion returns INCONCLUSIVE.
The Goose medians are about 1.23 times the best native median.
No power or throttle counters were sampled.
The timing difference stays unattributed.
Replay with `python3 validation/goose/csr/run.py --goose <path> --trials 5`.
The runtime-input result is one bounded traversal on one host.
The checkfree kernel uses `u32 upto targets` offsets and asserts `start <= end`.
It compiles and prints `297`.
The same kernel with plain `u32` arrays is rejected with a bounds-check diagnostic.
The harness compiles the three runtime sources and checks a valid graph and a wrong-output graph.
It also runs both checkfree controls.
The checked-index kernel validates targets as `u32 in nodes` during construction.
It compiles checkfree and prints `351`.
A target 9 aborts at construction with `index 9 out of bounds (length 6)`.
The command `python3 validation/goose/csr/run.py --goose <path>` passes.
The paired decision criteria stay unrun.
The Goose source backend is not added.

The authors' 7.16-second, 5.88-second, and 5.15-versus-5.24 figures stay their claims.
The default lanes stay unchanged.
This record tracks [#255](https://github.com/brittonr/compiler-lab/issues/255).

### Soteria bounded-invariant gate

The [receipt](../validation/soteria/receipt.json) pins iddqd at `a794b0`.
The host has OCaml 5.4.1, Rust 1.99.0, and dune 3.21.1.
The host has no Soteria source or opam installation.
The issue names no Soteria repository pin.
The lane did not start.

The receipt records the missing verifier.
The ordered-map harness keeps its single-leaf, callback, and omitted-Drop limits.
The default lanes stay unchanged.
This record tracks [#252](https://github.com/brittonr/compiler-lab/issues/252).

### CIRCT HW/Comb gate

The [receipt](../validation/circt/receipt.json) records the typed signed-scale probe.
The CIRCT 1.160.0 full release at `.tools/circt-full-1.160.0` provides `circt-opt` and `firtool`.
`hlstool --ir` emits the HLS IR with `hw` and `comb` operations.
`firtool` exports the IR to `validation/circt/signed-scale-hw.sv` with local variables disabled.
The HLS route emits a sequential handshake wrapper with clock, reset, valid, and ready.
The RTL-level HLS IR at `validation/circt/signed-scale-rtl.mlir` exports to Verilog and passes Yosys and Icarus.
A handwritten HW/Comb module emits the direct x/y/out interface without a handshake wrapper.
Its output is `validation/circt/signed-scale-direct.sv`.
Icarus simulates 67 direct combinational cases at `validation/circt/tb-signed-scale-direct.sv`.
Yosys reads the direct module and reports no check problems.
Icarus matches 67 direct cases against the independent Python model at `validation/circt/direct-reference.py`.
Yosys 0.62 reads the SystemVerilog, selects `signed_scale`, and reports no check problems.
Icarus Verilog 13.0 elaborates the module.
Yosys proves the shift and and modules equivalent to `validation/circt/ref-signed-scale.sv`.
Icarus simulates 67 clocked cases through the handshake wrapper at `validation/circt/tb-signed-scale.sv`.
The clocked cases use the same independent Python vectors as the direct module.
The requested combinational x/y/out interface still needs a direct HW/Comb schedule.
The composite data path is covered by the arithmetic equivalence and the handshake-only wrapper.
No separate composite equivalence is required.
The receipt outcome is `pass`.
The default lanes stay unchanged.
This record tracks [#126](https://github.com/brittonr/compiler-lab/issues/126).

### eBPF lane gate

The [receipt](../validation/ebpf/receipt.json) records the host and the missing runtimes.
The host has Clang 21.1.8 with BPF targets and LLVM objdump.
The ubpf interpreter and arm64 JIT ran the frozen program.
The host has no bpftool, llvmbpf, llc, or AOT runner.
The host is Darwin arm64.
The AOT lanes did not start.

The receipt records the missing runtime.
The exact-byte and proof-localized diagnostic claims stay unverified.
The default lanes stay unchanged.
This record tracks [#249](https://github.com/brittonr/compiler-lab/issues/249) and [#248](https://github.com/brittonr/compiler-lab/issues/248).

### Weak-memory litmus gate

The [receipt](../validation/weak-memory/receipt.json) records the host and the missing checkers.
The host has Miri under `nightly-2026-11-14` and the prepared sysroot.
The host has no herd7 or GenMC.
The lane did not start.
The receipt records the missing checkers.

The Miri seed matrix remains a separate lane.
The default lanes stay unchanged.
This record tracks [#263](https://github.com/brittonr/compiler-lab/issues/263).

### TLA-Verus pilot gate

The [receipt](../validation/tla-verus/receipt.json) records the host and the missing tools.
The host has Java 21.0.11 and Rust 1.99.0.
The host has no Verus verifier or TLA+ checker.
The pilot did not start.

The receipt records the missing tools.
The default lanes stay unchanged.
This record tracks [#264](https://github.com/brittonr/compiler-lab/issues/264).

### JSON Schema generation gate

The [receipt](../validation/json-schema/receipt.json) records the typify and jsonschema lane.
The valid instance round-tripped through the generated Rust.
The below-minimum instance was rejected by the oracle and accepted by the generated type, the expected typify numeric-bound limit.
The additional, type, and required instances were rejected by both.
The lane uses one draft-07 schema and five instances.
A later extension adds three more schemas.
The status schema covers an enum, a const, and a nullable property.
The tree schema covers a local recursive reference.
The keyword schema covers Rust keywords and a hyphenated property name.
The enum and nullable instances are rejected by both.
The const instance is the second expected typify limit.
The collision and false-schema controls record generation rejection.
The compile-failure control checks a planted generated build failure.
A further extension adds `oneOf`, `anyOf`, default, and absent-versus-null schemas.
The overlapping `oneOf` instance is a known mismatch.
The default and absent fixtures record known round-trip mismatches.
An external-type schema uses the `x-rust-type` allowlist for `std@1.0.0`.
A `PathBuf` instance round-trips through that type.
The external-denied control names `serde_json` and records an expected rejection.
The report records the typify and jsonschema lockfile pins and the lockfile digest.
Repeated runs reproduce the generated digests and classifications.
The extended lane uses nine generated schemas, 32 instances, and four controls.

The generator and oracle stay separate.
The default lanes stay unchanged.
This record tracks [#250](https://github.com/brittonr/compiler-lab/issues/250).

### SQL-to-Rust gate

The [receipt](../validation/sql-rust/receipt.json) records the bounded lane and the SQLite oracle.
The normal run returned `1|5`, `2|3`, and `4|9` from both the generated Rust and SQLite.
The negative control dropped the predicate, and the mismatch was detected.
The lane uses one table, one fixed query, and four rows.

The SQLite oracle stays independent of the generator.
The default lanes stay unchanged.
This record tracks [#262](https://github.com/brittonr/compiler-lab/issues/262).

### Hermetic LLVM toolchain gate

The [receipt](../validation/hermetic-llvm/receipt.json) records the pass and the earlier host gate.
The lane starts with a pinned LLVM root and a raw clang driver.
Three C cases produce identical normalized IR, identical object bytes, identical linked bytes, and identical run output.
The receipt keeps both object and linked digests.
The linked executables match byte for byte.
The driver-built executables differ, and the receipt keeps both digests.
The recorded tools name clang 21.1.8 and the LLVM 21.1.8 tools.
A differing case would stay `unverified` and keep both artifacts.
The lane checks build reproducibility, not compiler correctness.
The default lanes stay unchanged.
This record tracks [#261](https://github.com/brittonr/compiler-lab/issues/261).

### Nightly frontend jobs pilot

The [receipt](../validation/frontend-jobs/receipt.json) records eight cold pilots on nightly-2026-11-14.
The pilots compare job counts 1, 2, 4, and 8 on one large generated case.

| Jobs | First p50 (ms) | Repeat p50 (ms) |
|---:|---:|---:|
| 1 | 479 | 418 |
| 2 | 414 | 654 |
| 4 | 410 | 402 |
| 8 | 470 | 433 |

Both the O0 and O2 build archives name `--jobs-frontend=N`.
The p50 ranges overlap, and the two-job repeat is slower.
The pilot supports no speedup claim.
It does not cover a whole workspace or the incremental lane.
The default pins and comparison rules stay unchanged.

The [workspace receipt](../validation/frontend-jobs/workspace-receipt.json) records a clean workspace check.
It uses 16 synthesized members and a fresh target directory per trial.

| Jobs | Median (ms) |
|---:|---:|
| 1 | 309 |
| 2 | 271 |
| 4 | 271 |
| 8 | 274 |

Every build names the requested frontend flag.
The result is descriptive and supports no general speedup claim.
The workspace is synthetic and small.

The [incremental receipt](../validation/frontend-jobs/incremental-receipt.json) records two runs with three edits.

| Jobs | First edit mean (ms) | Repeat edit mean (ms) |
|---:|---:|---:|
| 1 | 243 | 240 |
| 2 | 405 | 407 |
| 4 | 489 | 482 |
| 8 | 247 | 248 |

Every edit rebuilds the case and keeps the expected output.
The no-edit control stays fresh.
The build output names the requested frontend job count.
The four-job cold arm is slower in both runs.
The edit timings are non-monotonic.
The results stay separate from the benchmark pilot.
This record tracks [#256](https://github.com/brittonr/compiler-lab/issues/256).

## Unavailable model evaluations

Some model evaluations need a named model or harness that the lab cannot call.
The record keeps the pins and the gate reason.
A missing model is unsupported, not a negative result.

### Xenos and Giannopoulos no-tools machine-code claims

The [post](https://x.com/AcousimHss/status/2124149496338862090) and [article](https://sgiannopoulos.github.io/blog/machine-code-programming/) claim that GPT-6.1 Sol, through Codex CLI 0.166.0 with tools removed, described and patched x86-64 ELF files.
The claims are the authors'.
They report same-length byte patches and three working ELF64 programs.
The site repo is pinned at `22dc86b4b31529fd082b1cd8c5c4b591edd8c0f8`.
It declares no license.
The logs and verification repos were private at filing.

The authors' 67,392-byte `ministat` and 2.4 tokens per byte are their figures.
The lab does not vendor the unlicensed benign artifacts.
The authors' malware sample stays out of scope.

The Codex CLI is version 0.167.0, not the named 0.166.0.
The named model and harness gate stops the Sol arm.
No stand-in was named in advance.
The lab did not call a model or build a prompt for the reading arm.
The lab built a 1368-byte x86-64 ELF word-count program with Zig 0.14.1.
The source, ELF, compiler command, hashes, and pre-registered facts are in
[`validation/machine_code`](../validation/machine_code).
The [receipt](../validation/machine_code/receipt.json) records the gate, the
artifact, and the fact list.
The ELF ran on aspen1.
The probes `a b\nc\n` and `one two three` print `2 3 6` and `0 3 13`.
The future reading arm needs the named model and a no-tools harness.
The future writing arm also needs hidden tests and an admitted isolated
`qemu-x86_64` or `native-candidate` profile.
Host execution of model bytes stays out of scope.
This record tracks [#275](https://github.com/brittonr/compiler-lab/issues/275).

## Share evidence

Preserve the original source, configuration, reports, command archives, identities, and relevant external inputs.
Record the exact reproduction command and host.
Review source files, absolute paths, stdout, stderr, and external tool logs for private data.
Environment digests in identity records do not make every other artifact safe to publish.

Do not distribute credentials, provider keys, private corpora, or third-party sources without permission.
For public reports, prepare a separate reviewed copy and identify every redaction.
A changed artifact no longer has the original content identity.
Do not describe a redacted copy as unchanged proof evidence.
Keep the original evidence under appropriate access control.

`runs/` is ignored local state, not a permanent project archive.
CI artifacts also expire according to workflow retention settings.
Use the [handoff guide](releasing.md) for long-term evidence and distribution requirements.

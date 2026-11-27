# Compiler coverage and guided campaigns

[Documentation index](index.md) · [Comparison workflows](workflows.md)

Compiler-lab measures compiler source coverage, not coverage of generated programs.
The fixed `coverage` command exports LLVM reports.
The `guided` command retains successful cases that reach new Cranelift source region entries.
Run commands from the repository root after the [development build](getting-started.md).

## Contents

- [Prepare coverage tools](#prepare-coverage-tools)
- [Export a fixed campaign](#export-a-fixed-campaign)
- [Run a guided campaign](#run-a-guided-campaign)
- [Select corpus parents](#select-corpus-parents)
- [Interpret live feedback](#interpret-live-feedback)
- [Reuse instrumented builds](#reuse-instrumented-builds)
- [Read campaign costs](#read-campaign-costs)
- [Check exact LLVM parity](#check-exact-llvm-parity)

## Prepare coverage tools

The Nix development shells supply `cargo-llvm-cov` 0.8.5, the version that the parity check verifies.
The check fails when a flake update changes that version.
Use the same version outside Nix, or the source regions can differ.
The selected Rust toolchain includes `llvm-tools-preview`.
Outside Nix, install the coverage tool locally and add its executable directory to `PATH`:

```sh
cargo install cargo-llvm-cov --version 0.8.5 --locked --root .tools
export PATH="$PWD/.tools/bin:$PATH"
cargo fetch --locked
cargo build --locked
```

Coverage builds use `--locked --offline` and need cached dependencies.
Setup needs network access if those dependencies are absent.
Each output directory must be new.

## Export a fixed campaign

```sh
./target/debug/compiler-lab coverage \
  --manifest-path Cargo.toml --cases 32 --seed 1 \
  --out runs/compiler-coverage
```

The command uses `cargo llvm-cov run --dep-coverage cranelift-codegen,cranelift-frontend`.
Worker processes execute the instrumented Cranelift compiler.
The run retains raw LLVM coverage JSON, a compact summary, command evidence, and the campaign report.
It removes its private `.build` directory after execution.
Storage use and cleanup results remain in `storage.json`.
That file holds `usage`, `limits`, `error`, and `build_removed`.
A storage stop keeps the used, maximum, available, and minimum counts in its `error` field.

`summary.json` holds `lines`, `regions`, and `functions` counts, with one `scope` line.
The metric describes LLVM-instrumented Rust source regions.
It does not measure ISLE rule coverage.
The fixed campaign does not select future cases from feedback.

## Run a guided campaign

```sh
./target/debug/compiler-lab guided \
  --manifest-path Cargo.toml --cases 32 --seed 1 --size 24 \
  --max-reduction-evaluations 128 --out runs/guided
```

`--max-reduction-evaluations` accepts `1` through `10000`.
An absent `--manifest-path` is an invalid argument, and the error names the path.
A directory manifest is also invalid, and the error says it is not a file at that path.
The controller uses one instrumented binary and preserves it with the run.
Isolated workers return numeric LLVM counters through process pipes.
The controller combines counts before it evaluates source regions.

The default retention criterion is `compiler-region`.
`--budget N` enables semantic witness search for `semantic` or `both` retention.
Semantic-only retention needs a positive `--budget`.

With semantic-only retention, a zero budget causes exit `2` before output creation or compiler preparation.
With a zero budget, `both` can still retain compiler-region gains.

The first retained case establishes the baseline.
Under the default criterion, a later case enters `corpus/` only if it passes and reaches new compiler source region entries.
Higher hit counts do not count as new coverage.
Failed cases never enter the corpus.

`baseline_region_entries` and `baseline_semantic_targets` record its compiler-region and semantic-target coverage.
Later cases can increase covered totals, but they do not replace either baseline.
An empty corpus leaves both baseline counts at zero.

One trial in each group of four uses a fresh generated case.
When retained cases exist, other trials change them.
Mutations affect integer operations, constants, branches, switches, loops, inputs, and step order.
The campaign remains within the bounded integer case language.
It does not accept arbitrary Rust or CLIF source.

| Artifact | Purpose |
| --- | --- |
| `guided.json` | Schema 6 trial records, parentage, gains, acceptance results, costs, and storage state. |
| `decisions.json` | Eligible parent sets, chosen actions, reasons, and policy and observation digests. |
| `corpus/` | Successful replay bundles that meet the selected retention criterion. |
| `trials/` | Temporary trial work. A completed campaign leaves those trials in `corpus/` or `failures/` |
| `failures/` | Failed cases and supported automatic reductions under `reduced/` |
| `region-entries.json` | Union of accepted source entries |
| `instrumentation/` | Preserved binary, mapping data, build identity, and preparation evidence |
| `timing.json` | Complete campaign cost fields |

Each trial record holds `parent`, `new_region_entries`, `retained`, and `timing`.


Successful trials discard temporary feedback after useful replay bundles remain in `corpus/`.
Supported failures trigger automatic [reduction](workflows.md#reduce-a-failed-case).
The campaign still returns failure after a successful reduction.
See [storage controls](workflows.md#control-run-storage) before large campaigns.

## Select corpus parents

The guided campaign accepts `--policy round-robin`, `--policy novelty-per-cost`, `--policy frozen-linear`, or `--policy seeded-random`.
The default keeps the round-robin parent order.
The seeded-random policy hashes the campaign seed and trial number.
The novelty policy scores each retained parent by new compiler-region or semantic entries per second.
The frozen-linear policy uses fixed novelty, target, and cost weights.
Every fourth trial still generates a fresh case.
The campaign writes `decisions.json` with the eligible set, action, parent, reason, and observation digest.

The policy cannot change budgets, seeds, retention, or failure predicates.
It cannot choose a parent outside the current corpus.
An empty corpus or an exploration trial chooses a fresh case.
The novelty policy is a deterministic fixture, not a trained model.
The policy digest binds the frozen weights.
A held-out evaluation compares the policies below.

### Held-out policy pilot

The [pilot](../validation/guided/pilot.json) compares the four parent policies on one warm three-case suite.
The suite uses seed 1, size 8, semantic retention, and witness-search budget 1.
The [round-robin](../validation/guided/round-robin/guided.json),
[seeded-random](../validation/guided/seeded-random/guided.json),
[novelty-per-cost](../validation/guided/novelty-per-cost/guided.json), and
[frozen-linear](../validation/guided/frozen-linear/guided.json) reports retain the
denominators, coverage, and costs.

| Policy | Retained | Regions | Targets | Seconds | Parents |
| --- | ---: | ---: | ---: | ---: | --- |
| round-robin | 2 | 11677 | 7 | 25.0 | fresh, 0, 1 |
| seeded-random | 3 | 11686 | 9 | 26.4 | fresh, 0, 0 |
| novelty-per-cost | 3 | 11686 | 9 | 25.0 | fresh, 0, 0 |
| frozen-linear | 3 | 11686 | 9 | 25.4 | fresh, 0, 0 |

The three policies that chose parent 0 retained a third case.
Round-robin chose parent 1 and did not.
The frozen-linear scorer matches the two simple controls.
It adds no measured coverage or cost benefit.
No trial produced a compiler failure or a semantic mismatch.
The decision is STOP for this suite size.
The full trial bundles were local. The retained reports are summaries.

A second [suite](../validation/guided/pilot-8.json) uses seed 2 and eight cases.
The same warm cache holds all four runs.
The [round-robin](../validation/guided/round-robin-8/guided.json),
[seeded-random](../validation/guided/seeded-random-8/guided.json),
[novelty-per-cost](../validation/guided/novelty-per-cost-8/guided.json), and
[frozen-linear](../validation/guided/frozen-linear-8/guided.json) reports retain the evidence.

| Policy | Retained | Regions | Targets | Seconds | Parents |
| --- | ---: | ---: | ---: | ---: | --- |
| round-robin | 4 | 12352 | 16 | 28.1 | fresh, 0, 0, 0, fresh, 3, 4, 0 |
| seeded-random | 3 | 11987 | 15 | 26.2 | fresh, 0, 0, 0, fresh, 3, 4, 4 |
| novelty-per-cost | 4 | 12352 | 16 | 26.3 | fresh, 0, 0, 0, fresh, 0, 0, 0 |
| frozen-linear | 4 | 12352 | 16 | 28.0 | fresh, 0, 0, 0, fresh, 0, 0, 0 |

The novelty and frozen policies match round-robin on coverage.
Seeded-random retains fewer regions and targets.
The learned scorer adds no unique benefit over the simple controls.
The decision remains STOP for this seed.

A second eight-case [suite](../validation/guided/pilot-8-seed3.json) uses seed 3.
The same warm cache holds all four runs.

| Policy | Retained | Regions | Targets | Seconds |
| --- | ---: | ---: | ---: | ---: |
| round-robin | 5 | 12214 | 8 | 28.5 |
| seeded-random | 5 | 12604 | 7 | 26.2 |
| novelty-per-cost | 5 | 12579 | 6 | 26.6 |
| frozen-linear | 5 | 12579 | 6 | 28.2 |

The policies trade regions and targets.
Seeded-random leads regions, and round-robin leads semantic targets.
The learned scorer splits the result with the novelty control.
No policy dominates, and the decision remains STOP across two seeds.

A live model adapter is available through `--policy-adapter`.
The guided compiler-failure controls use a hidden `--compiler-fault <program>` test aid.

### Compiler-failure controls

The hidden `--compiler-fault <program>` flag replaces the instrumented compiler for each trial.
The program must exist.
The replay and reduction commands use the fault program.
Each trial records a non-pass outcome and retains its failure bundle.
The report records the fault path and the fault digest.
The [round-robin](../validation/guided/fault-round-robin/guided.json), [seeded-random](../validation/guided/fault-seeded-random/guided.json), [novelty-per-cost](../validation/guided/fault-novelty-per-cost/guided.json), and [frozen-linear](../validation/guided/fault-frozen-linear/guided.json) controls all report `unverified`.
No policy bypasses the retained failure.

### External ranked actions

`--policy external --policy-actions <file>` reads ranked actions for each trial.
The file uses schema 1 and kind `guided-policy-actions`.
Each trial holds a candidate list with `action`, optional `parent`, and a finite `score`.
The [example](../validation/guided/external/actions.json) selects parent 0 at trial 1 and a stale parent 99 at trial 2.

The adapter chooses the highest finite score among eligible actions.
A fresh action needs no parent. A mutate action needs a parent in the current corpus.
An invalid score, stale parent, invalid action, or missing trial falls back to round-robin.
A trial with `"timeout": true` falls back with `fallback:adapter-timeout`.
A missing or undecodable file falls back with `fallback:missing-actions` and records the error.
The decision records `fallback:<reason>`.
The [missing-file run](../validation/guided/external-missing/guided.json) records the unavailable fallback.

The [run report](../validation/guided/external/guided.json) and
[decisions](../validation/guided/external/decisions.json) record the fallback.
The [replay](../validation/guided/external-replay/guided.json) reproduces the decisions without the action file.
The policy digest binds the action-file digest.
The full trial bundles were local.

`--replay-decisions <path>` reruns the campaign from a retained `decisions.json`.
The replay uses the recorded policy and actions.
It checks each action against the stable eligible set and observation digest.
A missing trial, changed action, stale parent, or changed corpus stops the replay.
The observation hash uses novelty features, not run timing.
The feature version is `guided-parent-v3`.

### Live policy adapter

`--policy external --policy-adapter <program>` runs one adapter process per eligible trial.
The host writes `<out>/policy/<trial>-request.json` and passes the request and response paths.
The request holds the feature version, trial, seed, eligible set, allowed actions, campaign size, and timeout.
The adapter writes an action trial with a matching `trial` number.
The candidate format matches the action file.
The host bounds the process with `--policy-timeout-ms`, which defaults to 5000.
The host bounds adapter calls with `--policy-budget`, which defaults to the case count.
A zero budget disables the adapter.
An exhausted budget records `fallback:policy-budget-exhausted`.
A missing, timed-out, malformed, oversized, or mismatched response falls back to round-robin.
The decision records `fallback:<reason>` and keeps the adapter outcome, elapsed time, request path, response path, and detail.
The run keeps the adapter digest, the call count, the budget, and the request, response, and process evidence.
A replay uses `decisions.json` and needs no adapter.
The [budget run](../validation/guided/external-adapter-budget/guided.json) records zero adapter calls and two completed cases.
The [live run](../validation/guided/external-adapter/guided.json) and [replay](../validation/guided/external-adapter-replay/guided.json) retain the evidence.

```sh
./target/debug/compiler-lab guided --cases 2 --seed 1 --size 8 \
  --retention semantic --budget 1 --policy external \
  --policy-adapter validation/guided/external-adapter/adapter.sh \
  --out runs/guided-adapter --build-cache runs/guided-cache
```

## Interpret live feedback

The metric counts executed, non-gap source region entries by filename, line, and column.
It does not count branch edges or ISLE rules.
Guided selection covers native Cranelift compilation of the existing integer case language.

The controller decodes coverage mappings once per binary.
A checksum-protected cache under `instrumentation/` binds mappings to the binary BLAKE3 hash and profile version.
Dense region IDs and bitsets control case selection.
Workers return counter values, not hit bits.
The evaluator preserves subtraction expressions, macro expansions, skipped regions, gap regions, and generic instantiation counts.

The controller sets `LLVM_PROFILE_FILE=/dev/null` before execution.
Workers also disable the LLVM exit-time writer.
The case path creates no raw profiles and executes neither `llvm-profdata merge` nor `llvm-cov export`.
Use `coverage` for full LLVM reports and independent comparisons.

The mapping reader supports version 6 and profile ABI 11 in little-endian, 64-bit Mach-O and ELF images.
These formats match the pinned Rust 1.99.0 and LLVM 23.1.1 build.
Other versions, MC/DC mappings, profile variants, uniform counters, offload counters, and continuous-profile mode receive rejection.
The live reader does not replace every `llvm-cov` feature.

Source filters use package-relative filenames.
The target set includes all `cranelift-codegen` files and the `cranelift-frontend` switch source.
Compiler identities preserve both package versions.

The filter removes optional dependency Git revisions because LLVM paths use package directories.
Cache reuse rejects a mapping with a different source filter.
LLVM parity checks use the same coordinate convention and compare complete entry sets.

Retained cases include `feedback.bin`, which binds the bitset to the mapping cache.
Coverage coordinates can change across compiler versions.
Do not compare entry counts across versions as a correctness or performance score.

Map and hit files use format 04.
Version 03 files receive rejection because they omit the frontend target.
The shared build-cache key also includes both coverage packages and the selected source set.

Seed 48 with size 8 starts with a dense switch.
This command exercises frontend `Switch` and the host's native jump-table emission:

```sh
./target/debug/compiler-lab guided \
  --seed 48 --size 8 --cases 1 --timeout-ms 60000 \
  --max-storage-mib 16384 --out runs/switch-guided
```

Inspect `region-entries.json` for frontend `src/switch.rs` and the host's native table-emission regions.
The [shape corpus](../src/switch.rs) also covers sparse labels, word boundaries, and repeated targets.

## Reuse instrumented builds

The run writes `coverage.json` in the standard instrumented export shape.
That export keeps `data`, `type`, and `version` at its top level.
The default shared cache is `.devenv/state/coverage-cache`.
Each run receives independent executable and mapping copies.
Cache eviction therefore cannot remove retained run evidence.

| Option | Default | Purpose |
| --- | --- | --- |
| `--build-cache PATH` | `.devenv/state/coverage-cache` | Select the shared cache directory |
| `--max-cache-mib N` | 512 MiB | Limit logical cache bytes, at least 1 MiB |

The `guided` command owns both options, and `coverage` does not accept them.
`--max-cache-mib` accepts `1` or more.
The parsed default for `--build-cache` is the absent value, which selects `.devenv/state/coverage-cache`.

The cache uses the run's minimum free-space limit.
Its size limit remains separate from the run limit.
Filesystem locks protect concurrent builds and atomic publication.
The [cache protocol checks](validation.md) describe finite-model and native evidence boundaries.

The BLAKE3 key covers package contents, dependency sources, manifests, lockfiles, Cargo configuration, toolchains, targets, tools, and compiler environment settings.
The build removes the temporary `NIX_BUILD_TOP` value.
Run artifacts, target directories, tool state, and cache directories do not enter package content scans.

Cold builds use `cargo-llvm-cov`.
The controller checks inputs again before publication and rejects a build if inputs change.
Reuse needs valid executable and mapping checksums.
A corrupt entry causes a real rebuild, not a substitute result.

`instrumentation/build-inputs.json` retains provenance and environment value hashes.
`instrumentation/build-cache.json` records `hit`, `miss`, or `corrupt`, publication state, and executable identity.
`instrumentation/build-cached.json` copies the cache build record into the run.
Application hashes use BLAKE3.
LLVM name references retain MD5 because LLVM defines that format.

Two real-build tests cover that cache.
A guided regression checks baseline counts under all retention policies.
They stay ignored by default, because each performs instrumented compilation.
Run them with the LLVM tools of the selected toolchain:

```sh
TOOLS="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/host: //p')/bin"
LLVM_COV="$TOOLS/llvm-cov" LLVM_PROFDATA="$TOOLS/llvm-profdata" \
  cargo test --locked --bin compiler-lab coverage:: -- --ignored
LLVM_COV="$TOOLS/llvm-cov" LLVM_PROFDATA="$TOOLS/llvm-profdata" \
  cargo test --locked --bin compiler-lab guided:: -- --ignored
```

## Read campaign costs

`timing.json` separates generation, replay, feedback decode, region evaluation, feedback writes, report writes, and complete command time.
`instrumentation/preparation.json` separates input scans, cache lookup, compilation, mapping, and installation.
`guided.json` also retains per-trial intervals.

Counter measurements separate engine execution, capture, JSON encode, JSON decode, and numeric merge.
Capture includes profile layout and writer setup.
Encode intervals exclude timing fields.
Replay includes process overhead and counter intervals.
Do not add those intervals to replay as separate costs.

A single campaign duration is not a statistical benchmark.
Use the [benchmark command](benchmarking.md) for fixed workloads, repeated samples, explicit cache states, and compatible baseline comparisons.

## Check exact LLVM parity

The parity checks compare live counter entries against LLVM exports from snapshots and raw profiles.
They cover four isolated-worker cases and six branch, macro, generic, and loop fixture inputs.

```sh
nix build .#checks.aarch64-darwin.coverage-parity --no-link --print-out-paths
nix build .#checks.aarch64-linux.coverage-parity --no-link --print-out-paths
```

Select the output for your host, or configure a matching native worker.
Successful outputs preserve instrumented images, profiles, snapshots, entry sets, commands, and comparison reports.
These checks establish parity for their fixtures and pinned formats, not all LLVM profile variants.

# Development and project checks

[Documentation index](index.md) · [Architecture](architecture.md) · [Changelog](../CHANGELOG.md)

Use the pinned project environment for development and verification.
Keep runtime behavior, CLI help, documentation, and retained evidence consistent.
See [setup](getting-started.md) before these commands.

## Contents

- [Run project checks](#run-project-checks).
- [Check installed commands](#check-installed-commands).
- [Measure generator detection](#measure-generator-detection).
- [Run nightly campaigns and planted-bug controls](#run-nightly-campaigns-and-planted-bug-controls).
- [Understand CI coverage](#understand-ci-coverage).
- [Change code and documentation](#change-code-and-documentation).
- [Report a defect](#report-a-defect).
- [Prepare a project handoff](#prepare-a-project-handoff).
- [Licenses and external inputs](#licenses-and-external-inputs).

## Run project checks

The devenv tasks define the combined development checks:

```sh
devenv tasks run lab:check
devenv tasks run lab:smoke
```

| Command | Scope |
| --- | --- |
| `devenv tasks run lab:check` | Native protocols, Rust and Nix format checks, Clippy, Rust tests, the Python suite, and documentation links |
| `devenv tasks run lab:smoke` | Four cases across the native Rust, C, C++, and Zig lanes. |
| `devenv tasks run lab:protocols` | Lifecycle, repair protocol, cache protocol, and real revision checks with lifecycle traces |
| `devenv test` | Rust tests, native protocols, and a native smoke run |

`lab:smoke` runs `run --lane native --cases 4 --timeout-ms 120000`.
`lab:check` depends on `lab:protocols`.
The protocol script builds the CLI with an explicit `target` directory.
Each invocation retains evidence under a unique `runs/protocols.*` directory.
The task definitions live in [`devenv.nix`](../devenv.nix).

For individual checks inside the development shell:

```sh
cargo fmt --all -- --check
nixfmt --check flake.nix devenv.nix $(find nix -name '*.nix' | sort)
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 -m unittest discover -s tests -p "test_*.py"
bash nix/protocols.sh
python3 nix/check-docs.py
```

Rust test builds use a 120-second default process timeout, so host load cannot change a test outcome.
`nix/check-docs.py` fails on a missing relative link, a missing anchor, a missing research-branch evidence file, or a shell block that bash cannot parse.

To run the documentation contracts in the project shell:

```sh
cargo test --locked --bin compiler-lab --test docs_cli_contract documented_
```

The unit tests check the command tree in process. The integration tests start the CLI that Cargo builds for the selected target directory.
You can set `CARGO_TARGET_DIR`. No separate `cargo build` is necessary.
The Rocq and F* contracts use the OCaml compiler and libraries from the project shell.

The `format` flake check is stricter: it formats every `*.nix` file under `nix/`, so a new file joins it without an edit.

Use `--offline` for Cargo checks only after dependency setup.
To format Nix source explicitly:

```sh
nix fmt flake.nix devenv.nix nix/*.nix
```

Resource-dependent and external-tool tests can remain ignored by default.
Consult the relevant [validation](validation.md), [build-system](build-systems.md), or [proof](formal-verification.md) guide before explicit optional checks.
An ignored check is not successful verification.

For all language integer, branch, and loop boundary checks:


```sh
cargo test --locked --test source_languages -- --ignored
```

These tests need each selected language tool on `PATH`.
The pinned development shells supply these executables.
The suite also covers C and C++, every masked shift count, loop limits, and seeded compositions.

The external consumer checks use Python 3:

```sh
python3 -m unittest discover -s tests -p "test_*.py"
python3 examples/consume.py smoke --lab ./target/debug/compiler-lab --out runs/consumer-check
```


## Check installed commands

The flake checks include format checks, installed CLI checks, coverage parity, and the library tests.
The package runs `cargo test --lib` with its retained fixtures and declared check tools.
A binary test needs compilers that the build sandbox lacks.
The binary tests run through `devenv tasks run lab:check` or `cargo test`:

```sh
nix flake check
```

Select native platform checks when you need separate evidence:

```sh
nix build .#checks.aarch64-darwin.smoke --no-link --print-out-paths
nix build .#checks.aarch64-darwin.wasm --no-link --print-out-paths
nix build .#checks.aarch64-darwin.coverage-parity --no-link --print-out-paths
```

Use your host's system identifier or a configured native worker.
An exported flake output alone does not show that its checks pass on every platform.
Installed repair sandbox controls must execute outside the Nix build sandbox:

```sh
nix run . -- validate isolation --out runs/installed-isolation --min-free-mib 64
```

Use a new output directory for each command.
See [validation checks](validation.md#tools-and-shells) for optional backend and debugger outputs.

The optional relibc checks need a native Linux host or configured Linux builder:

```sh
nix build .#checks.aarch64-linux.relibc --out-link runs/relibc-installed-check
```

Use `x86_64-linux` for the other supported native target.
The check builds the pinned static sysroot and exercises the installed CLI with lifecycle traces.
Read the [relibc contract](validation.md#relibc) for its source identities, controls, and evidence limits.

## Pin the lane tools

A lane reads its tool from PATH, and nix garbage-collects a store path that no GC root holds.
One collected CHICKEN path stopped a ready lane run during issue 56.
Pin every lane tool once:

```sh
python3 nix/setup-lane-tools.py
```

The installer reads the [lane packages](../nix/lane-tools.nix) for the current Nix system. Only Darwin needs `cctools` for `install_name_tool`.

The installer pins the selected output of each package in `.#laneTools.<system>`. Nix adds a suffix for each output other than `out`.
For example, `.tools/lane-tools/llvm-dev-dev` pins the `dev` output of `llvm-dev`.

The manifest at `.tools/lane-tools/manifest.json` records each resolved package path and binary version label.
A probe that prints no digit also records the store name, so drift stays detectable.
To check the installed pins:

```sh
python3 nix/setup-lane-tools.py --verify
```

`--verify` rejects missing or extra packages in the manifest. It checks the package links, binary names, and version labels against the recorded values.

The check does not establish that a new lockfile selects the same store paths. To refresh the pins, run setup without `--verify`.
Use the same command if an older manifest lacks `extraction-env` or records an absent `llvm-dev` link.

Then rerun every differential lane from pinned tools only:

```sh
nix/rerun-lanes.sh 3
```

Both runners select `bin` directories from the recorded store paths in package name order. They ignore extra directories under `.tools/lane-tools`.
System directories come last for host utilities. Each required lane command must exist in a recorded package.

To inspect the search path for a command, use `python3 nix/setup-lane-tools.py --runner-path ocamlopt`.
This mode checks the existing pins or installs them if the manifest is absent. It prints the path on standard output.

The differential runner needs no dev shell.
It builds the CLI once with the pinned Cargo and prints the executable path from the build report.
All four lanes use that executable. You can set `CARGO_TARGET_DIR` and select the native triple with `CARGO_BUILD_TARGET`.

The script copies the tool manifest beside the reports.
It runs the `verilog`, `datalog`, `prolog`, and `chicken` lanes into `runs/lanes-rerun-<stamp>`.
Run the language boundary suite the same way:

```sh
nix/rerun-boundary.sh
```

The runner selects the `source_languages` test target from its own checkout, even if you start it from a different Cargo project.
To execute one boundary test:

```sh
nix/rerun-boundary.sh --exact verilog_mixed_signed_ternary_mutation_produces_a_mismatch
```

Use `--list` to see which tests match without execution. A run with no matching tests returns an error, even if Cargo reports success.

The `extraction-env` pin supplies the library search paths for Rocq, Zarith, and the F* runtime.
The extraction tests use those paths instead of local OCaml installations.

That suite holds 18 language boundary tests and takes about 18 minutes.
The Lean toolchain arrives through elan instead, so this pin does not cover it.

## Measure generator detection

A generator change can lower the detection power of every lane.
The detection metrics measure that power without a compiler:

```sh
./target/debug/compiler-lab generator-metrics --generation scalar-v2 --size 96 --cases 40
```

The command prints raw counts and rates as JSON.
A single-step mutant changes one instruction in one way.
The ways are another operation, another comparison, swapped branch arms, a loop count off by one, or another loop operation.
Narrow instructions also admit the other extension and another width.
A mutant is silent when every case input keeps its expected result.

<!-- ste-disable paragraph-length sentence-length -->
| Metric | `scalar-v1`, size 24 | `scalar-v1`, size 96 | `scalar-v2`, size 24 | `scalar-v2`, size 96 |
| --- | --- | --- | --- | --- |
| Silent single-step mutants | 23.2% (5081 of 21903) | 73.8% (21390 of 28991) | 1.26% (576 of 45876) | 1.24% (773 of 62148) |
| Result depends on the first input | 55.8% | 0% | 100% | 100% |
| Final accumulator depends on the first input | 55.8% | 0% | 91.7% | 97.5% |
| Distinct results per case | 28.1 of 118.6 | 25.4 of 118.7 | 127.2 of 128 | 128.0 of 128 |
| Then-arm rate: Equal, UnsignedLess, SignedLess | 0%, 63%, 50% | 0%, 61%, 51% | 29%, 62%, 50% | 31%, 64%, 50% |
| Branches with identical arms | 11.1% | 10.4% | 0% | 0% |
| Right operands that are boundary words | 0.004% | 0.001% | 25.8% | 26.4% |
<!-- ste-enable paragraph-length sentence-length -->

The table uses seeds 1 through 120 at size 24 and seeds 1 through 40 at size 96.
`cargo test --locked --lib detection` holds committed floors for `scalar-v2` on the same seeds.
A generator change fails that test when more than 2% of the mutants are silent.
The test also fails when a dependence, branch, operand, or distinct-result floor drops.
Read the floors in [`detection.rs`](../src/detection.rs).

### Omitted stores in bounded-buffer cases

Use the bounded-buffer profile to measure one omitted write per static store site:

```sh
./target/debug/compiler-lab generator-metrics --generation bounded-buffers --seed 1 --size 24 --cases 32
```

The reference and mutant use the same input row and input buffer. Each call starts with a zeroed output buffer.
The mutant omits only the selected write. It keeps the accumulator, the checksum update, and every other instruction.
The metric compares the return word and every output word on each row.

Each site has one outcome:

- `detected`: At least one word differs. `first_difference` records the row, output index, expected word, and observed word. A null output index identifies the return word.
- `overwritten`: No final word differs. `by_step` identifies the next unconditional store to the same fixed index.
- `undetected-on-inputs`: No final word differs on the saved rows, and no later store overwrites that index.

Row, step, and buffer indices start at zero. A case with no stores contributes no mutant and has a null detection rate.
The [32-seed report](../validation/store_omissions/receipt.json) covers 65 stores under `bounded-buffers-v1`.
The output buffer exposed 45 omissions. Later stores overwrote the other 20. No return word changed.

For seed 2, steps 5, 11, and 25 write output word 0. Only omission of step 25 changes the final word.
These counts measure model faults on the saved rows, not compiler defects. The scalar detection rates and thresholds stay separate.

## Run nightly campaigns and planted-bug controls

[`nix/campaign.py`](../nix/campaign.py) runs one campaign over several lanes and sizes.
The seed defaults to the UTC date, so each night runs new cases.
Each lane and size gets its own seed range.

```sh
python3 nix/campaign.py --lanes clif,rust,c,cpp --sizes 24,96,256 --cases 200 \
  --compiler-matrix --out runs/campaign
```

Linux runs the full C-family matrix. macOS uses its default C and C++ drivers because TinyCC is not in its development shell.

The sweep job runs five cases at size 24 in the remaining sixteen lanes.
It leaves out Lean, because that lane needs a toolchain which the development shell does not pin.
A missing tool fails the sweep, so the nightly never reports a silent pass.

`report.json` records cases per hour, each failing seed, and its failure bundle.
It also records the generator metrics of the profile.
`summary.md` holds the same facts as a table.
If a lane stops without a final `campaign.json`, the driver reports `error` and counts only the [committed cases](results.md#campaign-reports).
The command exits with status 1 when a run fails or stays unverified.

[`nix/planted-bugs.py`](../nix/planted-bugs.py) is the control for the campaign itself.
Each entry in [`nix/planted-bugs.json`](../nix/planted-bugs.json) replaces one rule in a copy of the pinned Cranelift source.
The script builds compiler-lab against that copy and runs one CLIF campaign for each profile.
The unchanged build must pass the same seeds first.

```sh
cargo build --release --locked
python3 nix/planted-bugs.py --cases 200 --size 24 --out runs/planted-bugs
```

`report.json` records the number of cases run before the first wrong result for each bug and profile.
Every planted bug must cause a mismatch under `scalar-v2`.
A missing tool, crash, timeout, or incomplete campaign does not count as detection.

The weekly workflow also checks a fixed [LLVM wrong-code witness](https://github.com/llvm/llvm-project/issues/124387).
On that witness, Clang 19.1.7 at `-O2` differs from its `-O0` control and from Clang 20.1.8.
[`nix/known-clang-control.py`](../nix/known-clang-control.py) retains the source, commands, and results.
This witness depends on inlining across functions. It is not a seed that the wrapping case generator can produce.

For a local campaign with generated cases, set `CLANG19` and `CLANG20` to the paths of those two Clang drivers.

```sh
python3 nix/known-clang-control.py --affected "$CLANG19" --fixed "$CLANG20" \
  --runtime-cases 64 --seed 1 --out runs/clang-inline-control
```

Each case selects one bit from the XOR of two runtime inputs.
The `noinline` entry point calls a helper that Clang can inline.
The output directory retains each case's source, input pairs, and compiler results.
The `runtime_family` report counts detections separately from the fixed witness.
Both controls must match the reference, and at least one generated case must detect the defect.
Each schema 2 case calls one helper per operation, so the C and C++ lanes cross a function boundary that the optimizer inlines.
The generated arithmetic stays unsigned, so the lanes do not reproduce this signed-range defect.

## Understand CI coverage

| Workflow | Scope |
| --- | --- |
| [Native protocols](../.github/workflows/protocols.yml) | Linux and Darwin protocol checks, with larger bounds and Miri on scheduled or manual runs. It also runs the CLI unit suite and the Python suites. The same workflow builds the native package in the Nix sandbox |
| [Benchmarks](../.github/workflows/benchmarks.yml) | Weekly or manual release measurements and raw reports |
| [Build systems](../.github/workflows/build-system.yml) | Optional adapter validation and retained native build evidence |
| [Assembly proofs](../.github/workflows/assembly-proof.yml) | Finalized AArch64 artifacts and checker controls |
| [Statement audits](../.github/workflows/statement-audit.yml) | Isolated formal statement comparisons and pilot controls |
| [Documentation checks](../.github/workflows/docs.yml) | Links, anchors, shell blocks, and the CLI contract tests after a documentation change. |
| [Nightly campaign](../.github/workflows/campaign.yml) | Rotating-seed campaigns over four lanes and three sizes, a five-case sweep of the other sixteen lanes, and the planted-bug and historical-compiler controls. A failure opens or updates a `triage` issue. |

Lint workflow edits with `nix run nixpkgs#actionlint -- .github/workflows/*.yml`.
That run also lints the embedded shell blocks with ShellCheck.

Protocol, assembly, and statement-audit artifacts remain available for fourteen days.
Benchmark artifacts remain available for thirty days.
Campaign, planted-bug, and historical compiler artifacts remain available for ninety days.
Artifact retention is not permanent archival storage.
Preserve evidence separately when a release or defect report depends on it.

The protocol and documentation workflows run on every pull request.
Their push triggers still filter by path.

Once GitHub Actions billing is active, rerun both workflows on `main`.
Set branch protection to need both `package` and `protocols` matrix checks and the `docs` check.
Do not treat an absent workflow run as verification.

## Change code and documentation

1. Read the relevant source and its existing invariants.
2. Update every affected caller when a public contract changes.
3. Add behavior tests for observable boundaries, transitions, and failures when needed.
4. Execute the changed CLI path and inspect its report, not only its exit code.
5. Update the relevant guide and the `Unreleased` section in [CHANGELOG.md](../CHANGELOG.md).

[`docs/index.md`](index.md) owns documentation navigation.
The README owns the project overview and first comparison.
The [CLI reference](cli-reference.md) owns common workflow option defaults and constraints.
Topic guides own advanced commands and their prerequisites.
Use repository-relative links and keep commands relative to the repository root.

Document exact tool versions, necessary source inputs, platform limits, report locations, and non-success outcomes.
Keep model checks, concrete executions, and proof acceptance separate.
Do not convert controls, unsupported cases, or unavailable tools into successful results.
Do not link source documentation to ignored local run artifacts as supplied project evidence.

## Report a defect

Follow [CONTRIBUTING.md](../CONTRIBUTING.md#report-a-defect) for the defect-report requirements.
Use [results and evidence](results.md#triage-a-failure) to separate reference, candidate, environment, and resource failures.

## Prepare a project handoff

Follow the [handoff and release guide](releasing.md) for package checks, delivery records, archives, licenses, and distribution limits.
Use fresh reports for verification claims and the changelog for project history.

## Licenses and external inputs

Use either the [MIT license](../LICENSE-MIT) or the [Apache License 2.0](../LICENSE-APACHE) for compiler-lab, at your choice.
Keep the applicable license text and copyright notices with distributions.

The license wording remains verbatim.
File-local STE exceptions in the license files cover legal text only.
Do not rewrite legal terms to satisfy prose rules.

External compilers, build systems, checkers, models, and source corpora retain their own terms.
See [build-system licenses](build-systems.md#trust-and-licenses) and [proof tool notices](formal-verification.md).
The `relax-host` package installs the Relax MIT license and the credits of the standard library sources that Relax compiles.
See [Relax](validation.md#relax).
Some repair-corpus inputs remain untracked because redistribution terms are unclear.
A fresh checkout does not supply those private inputs.
See [fixed corpus prerequisites](proof-workflows.md#fixed-corpus).

## Check CI trust policy

Use Python 3 with PyYAML to check the workflow pins, bootstrap provenance, and job permissions.

```sh
python3 -B .github/ci/check_policy.py
python3 -B .github/ci/test_boundary.py
```

The tests use synthetic installer and publication inputs. They do not install Nix, publish a release, or open an issue.
Publication jobs need a protected `main` ref and explicit repository approval. The release publisher also needs a private destination and an approved tag.

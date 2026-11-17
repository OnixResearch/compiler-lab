# Development and project checks

[Documentation index](index.md) · [Architecture](architecture.md) · [Changelog](../CHANGELOG.md)

Use the pinned project environment for development and verification.
Keep runtime behavior, CLI help, documentation, and retained evidence consistent.
See [setup](getting-started.md) before these commands.

## Contents

- [Run project checks](#run-project-checks).
- [Check installed commands](#check-installed-commands).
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
The package runs `cargo test --lib`, because a binary test needs compilers that the build sandbox lacks.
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

The command runs `nix build --out-link .tools/lane-tools/<name> .#laneTools.<name>` for 27 tools.
That flake output stays outside `packages`, because flake checks need every package to be one derivation.
It writes `.tools/lane-tools/manifest.json` with each resolved path and version.
A probe that prints no digit also records the store name, so drift stays detectable.
Verify that the out-links and the manifest still agree, for example after a flake update:

```sh
python3 nix/setup-lane-tools.py --verify
```

Then rerun every differential lane from pinned tools only:

```sh
nix/rerun-lanes.sh 3
```

That script verifies the pins, copies the manifest beside the reports, and builds its PATH from the out-links.
It needs no dev shell.
It runs the `verilog`, `datalog`, `prolog`, and `chicken` lanes into `runs/lanes-rerun-<stamp>`.
Run the language boundary suite the same way:

```sh
nix/rerun-boundary.sh
```

That suite holds 18 language boundary tests and takes about 18 minutes.
The Lean toolchain arrives through elan instead, so this pin does not cover it.

## Understand CI coverage

| Workflow | Scope |
| --- | --- |
| [Native protocols](../.github/workflows/protocols.yml) | Linux and Darwin protocol checks, with larger bounds and Miri on scheduled or manual runs. It also runs the CLI unit suite and the Python suites. The same workflow builds the native package in the Nix sandbox |
| [Benchmarks](../.github/workflows/benchmarks.yml) | Weekly or manual release measurements and raw reports |
| [Build systems](../.github/workflows/build-system.yml) | Optional adapter validation and retained native build evidence |
| [Assembly proofs](../.github/workflows/assembly-proof.yml) | Finalized AArch64 artifacts and checker controls |
| [Statement audits](../.github/workflows/statement-audit.yml) | Isolated formal statement comparisons and pilot controls |
| [Documentation checks](../.github/workflows/docs.yml) | Links, anchors, shell blocks, and the CLI contract tests after a documentation change |

Lint workflow edits with `nix run nixpkgs#actionlint -- .github/workflows/*.yml`.
That run also lints the embedded shell blocks with ShellCheck.

Protocol, assembly, and statement-audit artifacts remain available for fourteen days.
Benchmark artifacts remain available for thirty days.
Artifact retention is not permanent archival storage.
Preserve evidence separately when a release or defect report depends on it.

The protocol workflow selects source, dependency, Nix, and workflow paths for push and pull-request events.
Documentation-only changes do not trigger those path-filtered checks.
Use manual checks when a documentation command changes.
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

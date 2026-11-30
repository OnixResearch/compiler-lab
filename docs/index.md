# compiler-lab documentation

[Project overview](../README.md) · [Contribute](../CONTRIBUTING.md) · [Changelog](../CHANGELOG.md)

Use these guides to build the CLI, compare compilers, interpret evidence, and deliver a reproducible project.
Start with a reader path, then use the topic references for exact prerequisites and limits.

## Reader paths

| Goal | Start | Continue |
| --- | --- | --- |
| Execute a first comparison | [Setup tutorial](getting-started.md) | [Results and evidence](results.md) |
| Configure a command | [CLI reference](cli-reference.md) | [Compiler workflows](workflows.md) |
| Investigate a failure | [Failure diagnosis](results.md#triage-a-failure) | [Replay and reduction](workflows.md) |
| Check failure reporting | [Unavailable-compiler control](getting-started.md#exercise-a-failure-control) | [Outcome semantics](results.md#outcomes) |
| Reproduce a wrong result | [Reduction tutorial](getting-started.md#reduce-a-deliberate-wrong-result) | [Compiler checks](validation.md#command-selection) |
| Select a validation method | [Compiler checks](validation.md#command-selection) | [Architecture limits](architecture.md#claims-and-limits) |
| Measure coverage or cost | [Coverage campaigns](coverage.md) | [Reproducible benchmarks](benchmarking.md) |
| Change the project | [Contribution guide](../CONTRIBUTING.md) | [Development checks](development.md) |
| Deliver source or a package | [Handoff and releases](releasing.md) | [Evidence distribution](results.md#share-evidence) |

## Topic guides

| Guide | Content |
| --- | --- |
| [Setup and first run](getting-started.md) | Requirements, Nix, devenv, Cargo, repeatable comparison, generation, replay, and setup failures |
| [CLI reference](cli-reference.md) | Options, limits, output paths, nested commands, and replay configuration |
| [Results and evidence](results.md) | Campaign and case fields, replay bundles, outcomes, exit codes, failure diagnosis, and privacy |
| [Compiler workflows](workflows.md) | Lanes, optional backends, replay, reduction, self-tests, storage, and version comparisons |
| [Scalar domain contracts](workflows.md#check-scalar-domain-contracts) | Independent references, explicit Rust/C/Go sources, boundary inputs, exact disagreements, and isolated repetition |
| [Compiler coverage](coverage.md) | Fixed reports, guided campaigns, live mappings, build caches, costs, and LLVM parity |
| [Reproducible benchmarks](benchmarking.md) | Workloads, cache states, raw samples, report interpretation, and baseline comparisons |
| [Compiler validation](validation.md) | Revisions, MIR, conformance, corpus, C libraries, source mutation, memory, protocols, targets, snapshots, and tool identities |
| [Optional build systems](build-systems.md) | Mantle, Crane, crate2nix, naersk, Nixpkgs, Buck2, and Bazel |
| [Formal verification](formal-verification.md) | Kani, AArch64 artifact proofs, Terrane, statement audits, static RISC-V proofs, and MM0 certificates |
| [External proof workflows](proof-workflows.md) | Verus, Vermilion, translation, provenance, mutant matrices, proof repair, and the fixed corpus |
| [Architecture](architecture.md) | Case semantics, source map, process boundaries, evidence identity, and limits |
| [Development](development.md) | Checks, pinned lane tools, CI scope, change requirements, and external inputs |
| [Handoff and releases](releasing.md) | Native package checks, source and binary delivery, identities, archives, license requirements, and distribution limits |

## Choose the correct evidence

- For a concrete compiler disagreement, use `run`, preserve the output, then use `replay` and supported `reduce` workflows.
- For new Cranelift source coverage, use `guided`. Use `coverage` for full LLVM reports.
- For repeatable latency measurements, use `benchmark`, not self-test or campaign timing fields.
- For compiler-state or process-protocol properties, select the relevant `validate` command.
- For proof acceptance, follow the exact checker gates and retained assumptions in the proof guides.

Model checks, observed executions, and proofs establish different claims.
Controls, unavailable tools, incomplete evidence, and resource failures do not establish success.
The [claims table](architecture.md#claims-and-limits) describes the main limits.

## Example conventions

All shell commands start at the repository root.
Unless a guide selects another environment, build with `cargo build --locked` in the project shell first.
Examples use the debug executable at `./target/debug/compiler-lab`.
Benchmarks use a release executable where stated.
The delivery guide exercises the installed Nix package separately.

The quick start and tutorial create a unique parent directory with `mktemp`.
The CLI creates child output directories that must not exist.
Execute related blocks in the same shell to preserve variables such as `RUN_DIR`.
For other explicit output paths, select a new path before each repeat.

Paths under `runs/` describe outputs that your commands create.
They do not refer to evidence supplied with a fresh checkout.
Replace clearly marked external input paths with your own pinned artifacts.
Optional Python inspection commands identify Python 3 as a separate prerequisite.

Optional setup can need network access, significant disk space, and a matching native platform.
A default development shell does not install every external checker.
Each guide states its own prerequisites and trust boundary.

## Source and project records

- [`Cargo.toml`](../Cargo.toml), [`Cargo.lock`](../Cargo.lock), and [`rust-toolchain.toml`](../rust-toolchain.toml): package and Rust identities.
- [`LICENSE-MIT`](../LICENSE-MIT) and [`LICENSE-APACHE`](../LICENSE-APACHE): dual-license terms and project copyright notices.
- [`flake.nix`](../flake.nix), [`flake.lock`](../flake.lock), [`devenv.nix`](../devenv.nix), and [`devenv.lock`](../devenv.lock): pinned environments and checks.
- [`src/validation/`](../src/validation/): validation adapters, proof manifests, and external tool pins.
- [`tests/fixtures/`](../tests/fixtures/): tracked fixtures, control inputs, and corpus manifests.
- [`docs/upstream-defects.md`](upstream-defects.md): defects found in other tools, with reduced reproducers, issue links, and statuses.
- [`CONTRIBUTING.md`](../CONTRIBUTING.md): contribution and review requirements.
- [`CHANGELOG.md`](../CHANGELOG.md): project history.

Run `./target/debug/compiler-lab --help` for the current command interface.
Use each subcommand's `--help` output for exact option names and accepted values.

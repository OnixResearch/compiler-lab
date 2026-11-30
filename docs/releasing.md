# Project handoff and releases

[Documentation index](index.md) · [Contribution guide](../CONTRIBUTING.md) · [Development checks](development.md)

Use this procedure to deliver source, a native package, and the evidence for its declared checks.
State exactly what the delivery contains and which checks pass.
A successful build does not establish universal compiler correctness or acceptance by every optional checker.

## Contents

- [Define the delivery](#define-the-delivery).
- [Release checks](#release-checks).
- [Build and exercise a package](#build-and-exercise-a-package).
- [Record identities and evidence](#record-identities-and-evidence).
- [Source and binary delivery](#source-and-binary-delivery).
- [External inputs and licenses](#external-inputs-and-licenses).
- [Final handoff](#final-handoff).

## Define the delivery

Read the current package version from `[package].version` in [Cargo.toml](../Cargo.toml).
Keep the [changelog](../CHANGELOG.md), CLI version, and delivery notes consistent.
This guide does not define a public registry publication or an automated release service.

| Delivery | Contents |
| --- | --- |
| Source | Project source, tests, fixtures, documentation, environment configuration, and lockfiles |
| Native package | Executable, declared host architecture, runtime dependencies, build identity, and applicable notices |
| Evidence | Commands, reports, compiler identities, controls, proof assumptions, and declared verification limits |

Record the source revision and any local changes that enter the delivery.
A commit identity alone does not describe uncommitted changes.
Do not describe a local working tree as the exact committed source without verification.

## Release checks

Use the pinned development environment and run the combined checks:

```sh
devenv tasks run lab:check
devenv tasks run lab:smoke
```

The first command checks native protocols, Rust and Nix format, Clippy, Rust tests, Python tests, and documentation links.
The second executes a four-case comparison across the native Rust, C, C++, and Zig lanes.
See [development checks](development.md#run-project-checks) for individual commands and installed package checks.

Execute the changed CLI paths and inspect their reports.
Record an optional check as not executed when its tool, platform, source, or resource prerequisite is absent.
An ignored test, unavailable tool, unsupported case, or expired CI artifact is not successful verification.

Select optional checks according to the delivery's claims:

- Use [compiler validation](validation.md) for revision, semantic, memory, target, and protocol claims.
- Use [coverage parity](coverage.md#check-exact-llvm-parity) for live mapping changes.
- Use [build-system validation](build-systems.md) for adapter product and reuse claims.
- Use [formal verification](formal-verification.md) and [proof workflows](proof-workflows.md) for exact proof admission.
- Use [benchmarks](benchmarking.md) for performance claims, with a compatible baseline and fixed profile.

Negative controls must produce their declared outcomes.
Do not replace a rejected control with an accepted proof or count every zero process exit as acceptance.

## Build and exercise a package

Run these commands from the repository root with Nix flakes support.
Uncached builds need network access and enough temporary and store capacity.
CLI storage options do not limit Nix builds.
Git-based flakes exclude untracked files.
Include new source and license files in source control before package checks.
Inspect missing inputs before the build:

```sh
nix build .#compiler-lab --no-link --dry-run
```

A dry run shows planned work, not installed package verification.
After setup, build with the pinned Rust toolchain, lockfile, source fileset, and library tests.
The [native protocol workflow](../.github/workflows/protocols.yml) selects `.#compiler-lab` on Linux and macOS. The package step returns the Nix build exit status.
The recipe leaves an existing `result` link unchanged:

```sh
PACKAGE="$(nix build .#compiler-lab --no-link --print-out-paths)"
nix develop --command python3 nix/check-package-version.py "$PACKAGE/bin/compiler-lab"
nix hash file "$PACKAGE/bin/compiler-lab"
cmp LICENSE-MIT "$PACKAGE/share/licenses/compiler-lab/LICENSE-MIT"
cmp LICENSE-APACHE "$PACKAGE/share/licenses/compiler-lab/LICENSE-APACHE"
```

The version check compares the selected executable with Cargo metadata. It stops on a mismatch and names the executable and both identities.

Create a unique evidence parent, then exercise the installed executable:

```sh
mkdir -p runs
DELIVERY_DIR="$(mktemp -d "$PWD/runs/delivery.XXXXXX")"
nix develop --command "$PACKAGE/bin/compiler-lab" run \
  --lane all --cases 4 --seed 1 --size 24 \
  --timeout-ms 120000 --out "$DELIVERY_DIR/comparison"
```

The CLI creates `comparison/` inside the existing parent.
Keep the parent path and the printed executable hash in your delivery records.
Confirm the campaign's completed count, pass count, failure count, lane, and compiler observations.
Use [results and evidence](results.md) for interpretation.

The pinned shell supplies Rust, C, Swift, Kotlin, and Java for this smoke run.
The executable alone does not install those external compiler prerequisites.
Use a matching native host or configured native builder for each target that you claim to support.

For a Cargo release-profile build without the Nix package:

```sh
cargo build --release --locked
python3 nix/check-package-version.py ./target/release/compiler-lab
```

Record this profile separately from debug measurements and Nix package evidence.
A release-profile build is not a guarantee of binary portability.

## Record identities and evidence

| Record | Purpose |
| --- | --- |
| Source revision and included local changes | Identify the delivered source |
| `Cargo.lock`, `rust-toolchain.toml`, `flake.lock`, `devenv.lock` | Preserve dependency and environment selection |
| Package version, executable hash, profile, host, and target | Identify the native artifact |
| Exact commands, arguments, and exit codes | Reproduce the declared checks |
| Reports, tool identities, source snapshots, and command archives | Preserve acceptance evidence and diagnostics |
| Optional checks not executed | Bound verification claims |
| Licenses, notices, and external source identities | Preserve provenance and distribution conditions |

Archive complete report directories rather than screenshots or success lines alone.
Retain expected control failures and incomplete results with their classifications.
A replay bundle preserves inputs and configuration, not a historical compiler installation.
Preserve the needed compiler artifacts when long-term replay depends on them.

CI evidence has finite retention.
The protocol workflow retains artifacts for fourteen days, and benchmark artifacts for thirty days.
Copy necessary evidence to an appropriate long-term archive before those periods expire.
Keep original evidence separate from reviewed public copies and document redactions.

## Source and binary delivery

A source delivery must include project licenses, the README, contribution guide, topic guides, changelog, Rust source, tests, fixtures, and environment configuration.
Exclude local tools, caches, credentials, run directories, core dumps, and private configuration.
[.gitignore](../.gitignore) identifies common local state, but it does not replace a distribution review.

The [Nix package source filter](../nix/package.nix) includes Cargo metadata, the toolchain file, both license files, `src/`, and `tests/`.
The package installs both notices under `share/licenses/compiler-lab/`.
The filter selects build inputs, not a complete documentation distribution.
Do not use that filtered source as the full project handoff.

A Nix store executable can depend on its store closure.
A copied executable path is not a self-contained installer for another machine.
Preserve the package through an appropriate Nix distribution method or supply reproducible build instructions with the complete source.
Do not claim portability across operating systems or architectures from one native smoke run.

## External inputs and licenses

Cargo metadata records the existing `MIT OR Apache-2.0` license choice.
[LICENSE-MIT](../LICENSE-MIT) and [LICENSE-APACHE](../LICENSE-APACHE) provide the corresponding legal texts.
Both files use the approved `compiler-lab contributors` copyright notice.
Preserve the applicable license texts and notices with source and binary distributions.
The legal wording remains verbatim, with named file-local STE exceptions instead of rewritten terms.

External compilers, models, build systems, proof checkers, and corpora retain their own terms.
Preserve upstream licenses, notices, source identities, and any distribution conditions.
See [build-system licenses](build-systems.md#trust-and-licenses) and [proof tool notices](formal-verification.md).

Some [repair-corpus inputs](proof-workflows.md#fixed-corpus) remain untracked because redistribution terms are unclear.
A fresh checkout alone cannot reproduce that complete corpus.
Do not include those private inputs in a public archive without permission.
State unavailable inputs and do not present manifest expectations as fresh proof evidence.

## Final handoff

- Confirm that source, package version, documentation, and changelog describe the same delivery.
- Execute the first-run instructions on the intended native host.
- Retain the package identity and complete reports for the declared acceptance checks.
- State platform, model, proof, resource, and external-input limits.
- Confirm distribution rights and include the applicable license texts and notices.
- Review archives for credentials, private source, paths, and raw logs.
- Verify that the recipient can find setup, results, contribution, and reproduction instructions.

Describe the verified scope rather than an unrestricted production-readiness claim.
The [architecture limits](architecture.md#claims-and-limits) remain part of the handoff.

## Verify CI delivery artifacts

The [delivery workflow](../.github/workflows/publish-verified-cli-deliveries.yml) tests the minimum Rust version and stable separately.
Dispatch on the default branch for native archives and the Linux image. The workflow does not publish a release.

Use the archive for the named target. Check its checksum and keep the build receipt.
Fresh jobs check Linux x86-64 on Ubuntu 22.04 and macOS arm64 on macOS 15. The image checks the C, C++, and JavaScript probes without host mounts.
Use only artifacts from the run whose clean verification jobs pass.

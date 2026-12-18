# Optional build systems

[Documentation index](index.md)

Topics: [Adapters](#adapters) · [Setup](#setup-and-phases) · [Native tools](#buck2-and-bazel) · [Mantle](#mantle) · [Reports](#reports-and-controls) · [Platforms](#platforms-and-ci) · [Trust](#trust-and-licenses)

## Adapters

`validate build-system` compares build products, not compiler backends.
Each adapter uses the same source snapshot, compiler, target, profile, features, and lockfile.
The Bazel source identity ignores its generated manifests, target tree, and module lock.
The Bazel actions receive `CC`, `CXX`, `LIBTOOL`, and the `libiconv` library path.
The [Bazel receipt](../validation/build_system/bazel-receipt.json) records the pass for the corpus fixture and the self-probe.
The existing `rustPlatform.buildRustPackage` package stays the Nixpkgs baseline.
The default shell and compiler lanes stay unchanged.

| Adapter | Integration | Reuse boundary |
| --- | --- | --- |
| `mantle` | Pinned Nickel inputs and Mantle interchange | Separate evaluation, planning, realization, and retained-state results |
| `crane` | `buildDepsOnly`, `buildPackage`, `cargoArtifacts` | Dependency artifacts after application and dependency edits |
| `crate2nix` | Preserved `Cargo.nix`, `buildRustCrate` | Per-crate derivations and regenerated dependency graphs |
| `naersk` | `buildPackage` with Cargo and rustc overrides | Dependency and application stages |
| `nixpkgs` | `buildRustPackage` with `cargoLock` and `cargoHash` | Vendored dependencies and complete package builds |
| `buck2` | Pinned Buck2, prelude, toolchain, private daemon | Native library, binary, and test targets |
| `bazel` | Pinned Bazel, `rules_rust`, toolchain, private output state | Native build and test targets with Build Event Protocol records |
| `bazel-rules-rs` | Pinned Bazel, `rules_rs`, lab toolchain, Cargo-built wrapper | The same targets without a Bazel-specific Cargo lockfile |

## Setup and phases

Run all commands from the repository root.
Use a new output directory for each command.
Setup gets tools and writes a receipt.
Prefetch gets dependencies and allows downloads.
Prefetch success is not a validation verdict.
Validation forbids downloads and remote substitution.

```sh
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter crane --adapter crate2nix --adapter naersk --adapter nixpkgs
nix develop --command cargo build --locked
nix develop --command ./target/debug/compiler-lab validate build-system \
  --adapter crane,crate2nix,naersk,nixpkgs --phase prefetch \
  --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-prefetch
nix develop --command ./target/debug/compiler-lab validate build-system \
  --adapter crane,crate2nix,naersk,nixpkgs --phase validate --check-lifecycle \
  --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-validation
```

Select one adapter or a comma-separated list.
Selections must be unique.
`--phase` defaults to `validate`.
`--setup` defaults to `.tools/build-system/setup.json`. An absent setup refuses as `unavailable`, and the report names the path and the setup script.
`--source` defaults to `.`, the current directory.
`--profile` accepts `dev` or `release` and defaults to `release`.

Setup accepts `--min-free-gib` for an extra free-space guard.
Validation limits apply independently through `Session`.
The setup compiler release must match `--toolchain`, which defaults to `1.99.0`.
Native validation needs the compiler host target from the receipt.
The source snapshot must contain `Cargo.lock` and `nix/package.nix`.
The lab retains a copy of the receipt in the output.

The snapshot copies files from the working directory, not the Git index.
It omits the root `target`, `runs`, and `result` paths and root `result-*` symbolic links.
A nested `target` directory stays in the snapshot unless its `CACHEDIR.TAG` starts with the standard cache signature.
A symbolic link in the selected source causes an error.

If `--out` is below the source root, the snapshot omits the output directory but keeps its sibling files.
The Nix, Buck2, and Bazel graph checks include Cargo manifests in retained `target` directories.

The Nix stream adapter writes native stderr to a file under the session budget.
It restores stdout together with its UTF-8 state and optional raw bytes.
The file-backed stderr stream keeps unknown pipe-encoding state.
An empty display string does not establish empty stderr.
Process status, exit code, and termination evidence remain unchanged.

Use the exact revisions and hashes in these tracked manifests:

- [Nix adapter pins](../src/validation/build_system/nix-pins.json): Crane, crate2nix, naersk, Nixpkgs, and rust-overlay.
- [Native adapter pins](../src/validation/build_system/buck-bazel-pins.json): Buck2, prelude, Reindeer, Bazel, and `rules_rust`.
- [Mantle pins](../src/validation/build_system/mantle-pins.json): producer, bootstrap tools, report profile, and local source revisions.

The native pins select Rust `1.99.0`, Buck2 release `2026-10-15`, Bazel `9.3.1`, and `rules_rust` `0.75.0`.
Mantle pins version `0.1.0` at `db98fd8bcf2d96614b8fe7f49ec131408b43018d`.
Its bootstrap uses `nightly-2026-04-08`, separate from the compiler under test.
Do not replace pinned inputs with current upstream branches.

## Buck2 and Bazel

Buck2 separates release provenance from runtime executable identity.
It compares source revision, executable BLAKE3, and native object build-ID forms with their corresponding identities.
The release archive SHA-256 pin stays mandatory.
An executable digest alone does not prove the upstream source-to-binary relation.

Buck2 setup gets Clang, LLD, LLVM utilities, and binary utilities from pinned Nixpkgs.
It preserves the `clang++` invocation name because that name can select C++ behavior.
Native commands use the fixed PATH from the receipt.
Bazel uses declared Bash and utility runtimes for actions and tests.
Bazel vendor refuses a `.cargo/config.toml` in a parent directory.
Move `$HOME/.cargo/config.toml` aside for the prefetch, then restore it.
Neither adapter falls back to the host PATH.
Buck2, Bazel, and Mantle workspace test runtimes include pinned Nixpkgs Git.

Project Skymetal ports Bazel to Rust in-tree.
The Java Bazel 9.3.1 binary stays the Bazel under test.
The in-tree `src/rust` bootstrap is a utility crate, not a second executable.

The proposed `rules_rs` 0.2.4 pin is commit `31551f214972aee5a0dc88a9dc129e6146235618` and release archive SHA-256 `01a2382f84742b7dbdcc4ca12750b073cd1e568e6e896b361f81bda33ac492df`.
The host built Bazel 9.3.1 and a trivial rules_rs binary with the default toolchain.
The lab Rust 1.99.0 toolchain built the same probe with a prebuilt process wrapper.
The wrapper comes from the default toolchain and stays a distinct bootstrap tool.
The [wrapper builder](../nix/build-process-wrapper.py) also builds it with Cargo from the pinned rules_rust archive.
The lab toolchain accepts that Cargo-built wrapper.
The [probe record](../validation/build_system/rules-rs-probe.json) keeps both results.
The default-off `bazel-rules-rs` arm is added.
It removes `cargo-bazel-lock.json`, adds a package alias for workspace path dependencies, and uses `cargo_only` crate deps.
A manual corpus target build printed `42`.
The [adapter record](../validation/build_system/rules-rs-adapter.json) keeps the command and product hash.
The full campaign needs a trusted Nix daemon.
On build-host, the trusted Linux daemon prefetches nine stages.
The validation passes every stage except the stale-generation control.
The stale-generation control is unsupported on this arm.
The compiler-lab self-probe test phase is skipped on this arm.
The macOS target fetch also fails in the rules_rs `@llvm` archive.
The [adapter record](../validation/build_system/rules-rs-adapter.json) keeps those gates.
The existing `bazel`/`rules_rust` arm stays unchanged.
No Skymetal or `bazel-rs` executable pin is added.

Prepare native tools, then prefetch and validate with distinct outputs:

```sh
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter buck2 --adapter bazel --adapter bazel-rules-rs --root .tools/build-system-native
nix develop --command ./target/debug/compiler-lab validate build-system \
  --setup .tools/build-system-native/setup.json --adapter buck2,bazel --phase prefetch \
  --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-native-prefetch
nix develop --command ./target/debug/compiler-lab validate build-system \
  --setup .tools/build-system-native/setup.json --adapter buck2,bazel --phase validate \
  --check-lifecycle --timeout-ms 600000 --max-storage-mib 32768 --min-free-mib 1024 \
  --out runs/build-system-native-validation
```

The optional identity regression needs the full checkout and build-system shell.
It does not add Python inputs to default package tests.

```sh
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::buck2_identity_checks_native_hashes_build_ids_and_release_binding \
  -- --ignored --exact
```

Run optional runtime regressions after native setup.
They check tool execution, not complete adapter acceptance.

```sh
export COMPILER_LAB_NATIVE_SETUP="$PWD/.tools/build-system-native/setup.json"
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::declared_cpp_driver_links_and_executes_standard_library_program \
  -- --ignored --exact
nix develop .#build-system --command cargo test --locked --lib \
  validation::build_system::buck_bazel::tests::declared_test_runtime_executes_bash_and_test_runner_utilities \
  -- --ignored --exact
```

## Mantle

Mantle realization needs x86-64 Linux, bubblewrap, and enabled user namespaces.
Setup needs exact sources for Mantle, onix-artifact, tigerstyle-rs, Octet, Cairn, Valence, and Basalt.
Private Cargo sources need complete Git object histories, not only pinned source trees.
The manifest records multiple revisions for some source repositories.
Keep all pinned objects available.

Set these variables to local checkouts with the pinned objects before setup:

```sh
export MANTLE_SOURCE=/absolute/path/to/mantle
export ARTIFACT_SOURCE=/absolute/path/to/onix-artifact
export TIGERSTYLE_SOURCE=/absolute/path/to/tigerstyle-rs
export OCTET_SOURCE=/absolute/path/to/octet
export CAIRN_SOURCE=/absolute/path/to/cairn
export VALENCE_SOURCE=/absolute/path/to/valence
export BASALT_SOURCE=/absolute/path/to/basalt
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter mantle --root .tools/build-system-mantle \
  --mantle-source "$MANTLE_SOURCE" --artifact-source "$ARTIFACT_SOURCE" \
  --tigerstyle-source "$TIGERSTYLE_SOURCE" --octet-source "$OCTET_SOURCE" \
  --cairn-source "$CAIRN_SOURCE" --valence-source "$VALENCE_SOURCE" \
  --basalt-source "$BASALT_SOURCE"
```

Setup checks source identities.
Setup-local Git configuration changes transport paths, not canonical lockfiles or exact source identities.
Archives preserve every vendor file, including nested directories named `target`.
The writer excludes only source-root `.git` and `target` directories.
Do not place credentials in source bundles or build environments.

Run Mantle as namespace root with `unshare --user --map-root-user`.
Storage accounting can then read kernel-created mode-000 overlay work directories.
This does not change host credentials or file permissions.
Inner process and network isolation stay active.
Tool archives and workspace builds need a larger finite budget than the small corpus alone.

```sh
nix develop .#build-system --command unshare --user --map-root-user -- \
  ./target/debug/compiler-lab validate build-system \
  --setup .tools/build-system-mantle/setup.json --adapter mantle --phase prefetch \
  --timeout-ms 1800000 --max-storage-mib 131072 --min-free-mib 1024 \
  --out runs/build-system-mantle-prefetch
nix develop .#build-system --command unshare --user --map-root-user -- \
  ./target/debug/compiler-lab validate build-system \
  --setup .tools/build-system-mantle/setup.json --adapter mantle --phase validate \
  --check-lifecycle --timeout-ms 1800000 --max-storage-mib 131072 --min-free-mib 1024 \
  --out runs/build-system-mantle-validation
```

Mantle creates run-local output and native state directories before planning.
It preserves retained outputs for warm reuse.
The pinned producer emits plan and build fields absent from upstream report contracts.
The lab uses the declared `compiler-lab-mantle-report-contracts-v1` profile for those reports.

Setup applies the [contract patch](../nix/mantle-report-contracts.patch) to a separate Nix source derivation.
Executables and build recipes still use original pinned source.
JSON Schema and Nickel admission use corrected contracts.
Setup executes positive fixtures, original fixture rejections, and focused negative controls through pinned Nickel.
Controls cover nested records, numeric domains, UTF-8 bounds, semantic predicates, invariants, and unknown fields.

The profile records original and corrected sources, contracts, generators, and patch hashes separately.
Before Python admission, Rust checks profile hashes, raw tool paths, and executable digests.
Runtime checks also verify source and runtime-directory NAR hashes.
Old or altered receipts cannot authorize reports.
Upstream rejection evidence stays separate from corrected-profile acceptance.

After a Mantle driver change, repeat the Mantle setup command to record the new driver digest.

## Reports and controls

Validation checks cold builds, warm reuse, source edits, dependency edits, lockfile changes, features, and build-script output.
Retained-state products must match fresh-state products and direct Cargo results.
Compiler-lab products must execute the existing self-probe.
Controlled compilation failure, stale generated inputs, invalid dependencies, and timeout stay separate from unexpected failures.
The direct timeout control needs a process timeout and evidence that the build script started.
The check accepts `compiler-lab:timeout-control-entered` from Cargo output or the marker file because Cargo can capture build-script stderr.
A normal exit, a failure, or a storage limit does not count as a timeout, even with the marker.
The 180-second budget covers cold dependencies before the build script starts.
Read `outcome` and `matched` in `reference/controls/<control>.json`. If a direct control does not match, the campaign stops before the next build.

The direct Cargo reference must pass both answer-library tests and the consumer test for the feature and build-script value.
The test counts must match the individual results. An ignored or filtered corpus test prevents acceptance.

If a direct Cargo build or test fails, `report.json` names the project, revision, and command record.
The detail includes the process status, the exit code if present, and the captured Cargo diagnostic.
A nonzero Cargo exit reports `fail`. A timeout or storage limit retains its own outcome.
If the offline cache lacks a locked dependency, run the prefetch phase with the same setup.
A failed reference does not establish an adapter failure.

Mantle checks the test counts for each workspace harness. At least one test must pass across the workspace.
An empty doctest target is valid. A failure, a filter that excludes tests, or a missing test summary prevents acceptance.

Reports retain source identities, lockfiles, generated build files, settings, tool versions, commands, product hashes, and native observations.
The lab checks output, exit status, and test outcomes separately from native build reports.
Malformed or unsupported reports cannot establish success.
Unsupported stages and absent tools produce non-success outcomes.
A build-system detail ends with one full stop.
Owned cancellation must stop requested work without termination of unrelated builders.
The command does not clear shared stores or change user configuration.

After the campaign completes, the stage and adapter summaries use this priority order, highest first:
`harness_error`, `storage_limit`, `timeout`, `fail`, `unavailable`, `unverified`, `unsupported`, `pass`.
For equal failures, the first entry in report order supplies the detail.
A stage failure names the adapter, project, revision, and state (`fresh` or `retained`).
If the stage has no diagnostic, the summary uses its native diagnostic.
An accepted negative control counts as `pass`, not as its native outcome.

Read `report.json` by adapter and stage.
Check `phase` first because a successful prefetch is not validation.
Inspect the adapter detail, stage controls, product comparisons, and command archives.
Use [validation reports](validation.md#reports) for exit codes and common limits.
Do not classify an intended control failure as an unexpected product failure.
Preserve all evidence before a new attempt with a new output directory.

## Platforms and CI

The opt-in [build matrix](../.github/workflows/build-system.yml) retains successful and failed evidence.
Private release assets can carry reports when Actions artifact storage is unavailable.
Private source transport needs a private repository and the exact source release tag.
The workflow limits token exposure to source download and evidence upload.
Source archives and reports retain their upstream license obligations.

Linux jobs use Ubuntu 22.04.
The workflow checks user mapping and separate network namespaces before isolation-dependent adapters.
Approved cleanup removes only Android and .NET SDK directories from temporary Linux runners.
The matrix selects all seven adapters on Linux.

Set `include_darwin` for manual runs, or `COMPILER_LAB_BUILD_SYSTEM_DARWIN=true` for verification-branch pushes.
Darwin excludes Mantle realization.
Unsupported Mantle hosts return `unavailable` with a non-success exit.
The report takes its outcome from the adapter outcomes.
Normal hosted stages pass `--timeout-ms 1800000`, a 30-minute process deadline.
Controlled timeout cases retain short deadlines.

These procedures replace machine-specific campaign tables.
They do not claim a current successful campaign on any platform.
Use reports from your own selected host and pinned inputs as evidence.

## Cargo 1.100 shared build directories

The opt-in scenario alternates two worktrees through one Cargo 1.100 intermediate build directory. The scenario is default off.

The [manifest](../validation/cargo_shared/manifest.json) pins the toolchain, target, steps, expected products, and controls. The fixtures are local path packages: an answer library, a proc-macro library, and a consumer with a build script.

Run:

```sh
python3 validation/cargo_shared/run.py --out validation/cargo_shared/receipt.json
```

The runner resolves Cargo and rustc 1.100.0 with `rustup`. It generates the lockfile and copies the fixture to two worktrees. The shared build directory holds the intermediate state. Each worktree keeps its own target directory.

The products are 49, 50, 149, and 54. The A steps restore 49. The source edit, the extra feature, and the build-script input each change one dimension. A no-op step repeats the base product.

Four fresh private builds agree with the retained products. The stale control runs the A binary against the B feature expectation. It exits 0 with 49 and is rejected. The shared-target case runs A, B, A with one target directory and checks each immediate product.

The [receipt](../validation/cargo_shared/receipt.json) records the toolchain, fixture and lock hashes, directories, commands, raw Cargo JSON, executables, products, and controls. The executable comes from the Cargo JSON `executable` field.

The scenario covers one host target. The fixture uses local path dependencies only. The shared-target case checks immediate products, not concurrency. The stale control is a deliberate mismatch, not a compiler defect. The lane does not change the pinned 1.99 build-system baseline.

## Trust and licenses

Tool bootstrap compilers stay separate from the compiler under test.
The selected compiler, upstream tools, Nix store, sandbox configuration, host, and product checker stay trusted.
Matching products or receipts do not prove compiler correctness, global reproducibility, complete sandbox protection, or release readiness.

| Source | License record |
| --- | --- |
| Mantle | `AGPL-3.0-or-later` in the [Mantle manifest](../src/validation/build_system/mantle-pins.json) |
| Crane and crate2nix | `MIT OR Apache-2.0` in the [Nix manifest](../src/validation/build_system/nix-pins.json) |
| naersk, Nixpkgs, rust-overlay | `MIT` in the Nix manifest |
| Buck2 | [Apache-2.0](https://github.com/facebook/buck2/blob/9a1876786f32806f6b65fc51f4c1c3077efc38a5/LICENSE-APACHE) |
| Reindeer | [MIT](https://github.com/facebookincubator/reindeer/blob/f5f72fb48cdad0a3814d26fca0930144e658cf0b/LICENSE) |
| Bazel | [Apache-2.0 and notices](https://github.com/bazelbuild/bazel/blob/9.3.1/LICENSE) |
| `rules_rust` | [Apache-2.0](https://github.com/bazelbuild/rules_rust/blob/0.75.0/LICENSE.txt) |

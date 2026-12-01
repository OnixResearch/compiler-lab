# Mantle dependency edit

Use native x86-64 Linux with Nix, bubblewrap, and enabled user namespaces.
Run these commands from the compiler-lab root.
Reserve space for two private Mantle stores per revision and the Nix tool closures.

## Baseline setup

Supply local Git repositories that contain all pinned objects.
The setup command uses the original source for the producer and a separate corrected source for report checks.
Do not change the baseline pin.

```sh
export MANTLE_SOURCE=/absolute/source/mantle
export ARTIFACT_SOURCE=/absolute/source/onix-artifact
export TIGERSTYLE_SOURCE=/absolute/source/tigerstyle-rs
export OCTET_SOURCE=/absolute/source/octet
export CAIRN_SOURCE=/absolute/source/cairn
export VALENCE_SOURCE=/absolute/source/valence
export BASALT_SOURCE=/absolute/source/basalt
nix develop .#build-system --command python3 nix/setup-build-system.py \
  --adapter mantle --root .tools/build-system-mantle \
  --target x86_64-unknown-linux-gnu \
  --mantle-source "$MANTLE_SOURCE" --artifact-source "$ARTIFACT_SOURCE" \
  --tigerstyle-source "$TIGERSTYLE_SOURCE" --octet-source "$OCTET_SOURCE" \
  --cairn-source "$CAIRN_SOURCE" --valence-source "$VALENCE_SOURCE" \
  --basalt-source "$BASALT_SOURCE"
```

## Candidate setup

Use the maintainer's locked source and build instructions for the selected candidate.
This runner supports the native commands and Mantle 0.1.0 v1 interchange format.
It does not select or build the candidate.
Use the baseline compiler for a comparison that changes only the producer.

Supply a separate `setup.json`:

| Field | Value |
| --- | --- |
| `schema` | `1` |
| `target` | `x86_64-unknown-linux-gnu` |
| `toolchain` | Absolute compiler root with `bin/{cargo,rustc,rustdoc}` |
| `sources.mantle` | Absolute original candidate source, with `lib/lib.ncl` and report contracts |
| `tools.mantle` | Absolute candidate executable path |
| `tools.mantle-contract-profile` | Absolute candidate profile path |
| `identities.mantle-revision` | Full Git commit |
| `identities.mantle-report-contract-profile` | Candidate profile ID |
| `identities.mantle-report-contract-profile-sha256` | Profile SHA-256 |

Use the baseline tool map as a reference for support tools.
Set the absolute paths for `mantle-{nickel,python,shell,busybox,coreutils,git,tar,linker,ld,bwrap,fusermount3,nix,nix-store,driver}`.
The `mantle-coreutils` path is a directory.
The `mantle-python` interpreter needs `jsonschema` and `blake3`.
The `mantle-driver` path is this checkout's `nix/build-system-mantle.py`.
Compiler and builder inputs must be Nix store paths.

Supply the candidate profile:

| Field | Value |
| --- | --- |
| `schema` | `1` |
| `id` | Candidate-specific profile ID |
| `profile_path` | Absolute profile path |
| `interchange` | `mantle-0.1.0-v1` |
| `original` | Object with `source`, `revision`, `nar_hash`, and `sha256` |
| `runtime_tools` | Map from tool key to identity object |

Use `runtime_tools` entries with `path` and `sha256` for each tool except the profile itself.
Add `compiler-cargo`, `compiler-rustc`, and `compiler-rustdoc`.
Use `nar_hash` instead of `sha256` for `mantle-coreutils`.
Add `revision` to the `mantle` identity.

The source `sha256` map has the six relative paths below as keys.
Use `null` only for an absent original artifact with an explicit correction.

```text
schemas/machine-contracts/doctor-report.schema.json
schemas/machine-contracts/doctor-report.contract.ncl
schemas/machine-contracts/build-plan-report.schema.json
schemas/machine-contracts/build-plan-report.contract.ncl
schemas/machine-contracts/build-json-report.schema.json
schemas/machine-contracts/build-json-report.contract.ncl
```

For a correction, add profile entries `corrected: {source, nar_hash, sha256}` and `patch: {path, sha256}`.
Set `sources.mantle-contract-profile` in the setup to the separate corrected source path.
Use only a patch for the selected revision.
The runner refuses the historical release patch for candidates.

Use `sha256sum PATH` for file hashes.
Use the command below for source and package directory hashes.
Record both setup digests from the trusted builds before the run.
The setup declares provenance. It does not prove that the compiler built the executable from the named source.

```sh
nix --extra-experimental-features 'nix-command flakes' hash path --sri --type sha256 PATH
```

## Run and replay

Set `BASELINE_SHA256` and `CANDIDATE_SHA256` to the recorded setup digests.
Set `CANDIDATE_SETUP` to the separate candidate setup path.
Use a new output directory directly under an existing parent.

```sh
mkdir -p runs
nix develop .#build-system --command unshare --user --map-root-user -- \
  python3 validation/mantle_dependency_edit/run.py run \
  --baseline .tools/build-system-mantle/setup.json \
  --baseline-sha256 "$BASELINE_SHA256" \
  --candidate "$CANDIDATE_SETUP" --candidate-sha256 "$CANDIDATE_SHA256" \
  --phase validate --timeout 1800 --out runs/mantle-dependency-edit
```

For acquisition only, use `--phase prefetch` and a different output directory.
This fixture has no registry or Git Cargo dependencies.
Locked offline Cargo metadata checks that both packages are local.
A prefetch-only run does not pass the rebuild check.

The initial product must exit zero and print exactly `41\n` on stdout.
The runner changes only `value/src/lib.rs`.
The warm and clean Mantle builds use identical edited recipes and different state.
Direct Cargo uses a new Cargo home and target.
All three edited products must exit zero and print exactly `42\n` on stdout.

The control substitutes the retained initial product for the warm product check.
The substituted product must exit zero, print `41\n`, and fail the `42\n` check.
A real warm `41\n` with passing clean and Cargo products is a stale warm result.
Executable digests identify product bytes. They do not compare program behavior.

Save the printed receipt digest separately as `RECEIPT_SHA256`.
Verification checks the retained evidence without executing products.
Replay uses the original setup paths and checks their identities.
It runs the experiment with fresh state.
The receipt covers retained evidence but not the mutable stores.

```sh
python3 validation/mantle_dependency_edit/run.py verify \
  --out runs/mantle-dependency-edit --receipt-sha256 "$RECEIPT_SHA256"
nix develop .#build-system --command unshare --user --map-root-user -- \
  python3 validation/mantle_dependency_edit/run.py replay \
  --prior runs/mantle-dependency-edit --receipt-sha256 "$RECEIPT_SHA256" \
  --out runs/mantle-dependency-edit-replay
```

## Local verification and limits

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests \
  -p test_mantle_dependency_edit.py
```

The local host is arm64 Darwin.
No `.tools/build-system-mantle/setup.json` or release source bundle was present in the local setup directories.
The assignment did not name a candidate revision, executable, or contract profile.
These are setup limits, not observed build failures.

The pinned release is Mantle 0.1.0 at `db98fd8bcf2d96614b8fe7f49ec131408b43018d`.
Setup also needs the historical `compiler-lab-mantle-report-contracts-v1` profile and its transitive source objects.
See `local_source_pins`, `cargo_source_pins`, and `source_prerequisites` in [mantle-pins.json](../../src/validation/build_system/mantle-pins.json).
The list below identifies some required objects. The pin file gives the full inventory.

```text
mantle-build-contract  0bbab77e23ab95caa4e4184b9945cfaa5c8040e2
onix-artifact          e41340bec587b6d049b5cc518ec7db925dde84be
onix-artifact          5f3962d7471d1547e044f57daeda72f56621fd52
tigerstyle-rs          bbf5fbb60679668ca8c42593fd617db2d0f89b43
basalt                 4c5c9e919b4573a7865559db2dc98a99c0c58144
valence                15e72b5a330b08139ac7c809ac31e7e87f825b22
valence                1f4f6fe903a34c22d2cda53cd534ce58bbf84147
```

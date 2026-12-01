# Octet compiler fact qualification attempt

## Result

The lab collector produced a qualified pair for rustc 1.99.0 and rustc 1.99.1.
The comparison report gives `qualified: true` and an empty difference list.
Both sessions observe all eight inventory facts in the optimized MIR phase.
The Octet collector remains unavailable.
This record does not claim an optimized MIR fact from Octet.

## Bound input

The fixture, manifest, lockfile, and inventory match the retained digests.

| Input | SHA-256 |
| --- | --- |
| `inventory.json` | `cd7aaf2a14ddc67787553e20c9ac42dd524c0ebc71181787d7ff6fb34949e30d` |
| `fixture.rs` | `a6ddfb7f58f6035a0fc5363dc08cb2b40bacd359352238af3963f95b68f62ad2` |
| `extractor.rs` | `1c96ba5dfb73696a273a55a02482fa7515599d4fc4f4125e4d3ce28cb9bf76bc` |

The target is `aarch64-apple-darwin`.
The requested features and dependencies are empty.
The requested MIR phase is `optimized`.

## Tool identities

| Role | Compiler | Commit | Driver SHA-256 | Collector SHA-256 |
| --- | --- | --- | --- | --- |
| Baseline | `rustc 1.99.0 (b940084d7 2026-09-28)` | `b940084d7eb6a299eb4bfeb8e34901bc051e7ac4` | `17b7b2520e11aaa79087493fb8ad1140382b959eed3f00c3e8635cc000b63a4d` | `16c62cd1e21eb10876bbe3fef0196c535324b258f959e77560dee4cba0e205c4` |
| Candidate | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` | `58cf8f9c35b355199727627d07ae34a4e2846d67` | `ebf983c7473eac96e90a4201ca969801ac53a3cf4abc8f27b0021d53fb148395` | `0a72afaa482372ccb2592a76fee657d6714909571f7a2ad8e6a16455895f15d3` |

Both capture records retain the sysroot path, target rlib digests, tool argv, and raw file digests.
The mapping is `lab-smir-v1/fixture-v1`.
The two raw records are equal because all observed facts agree.
The capture files carry the distinct compiler identities.

## Search

The attempt used these search commands.

```
find /Users/brittonr/git -maxdepth 4 -iname '*octet*' -not -path '*/.git/*'
find /Users/brittonr/git -maxdepth 3 -path '*/.git/config' -print0 | xargs -0 grep -il octet
find /nix/store -maxdepth 4 -name 'octet-architecture.contracts.ncl'
grep -E 'rustc-dev-1\.99|rust-std-1\.99|nickel-1\.16\.0' /tmp/store.txt
```

The search found no Octet source in the sibling repositories.
The search found no Octet source or Nickel executable in the Nix store.

The attempt obtained the pinned source from these URLs.

```
https://github.com/OnixResearch/octet.git
https://codeload.github.com/OnixResearch/octet/tar.gz/49c0d3ec0c3cce50449dfad13800f5ed702e7ee1
```

## Closure

The Nix store contains rustc 1.99.0 and rustc 1.99.1 outputs.
The store does not contain a `rustc-dev` output for these releases.
The store contains Nickel 1.16.0 derivations and no Nickel executable.
The store contains no Octet package.
The sibling repositories contain no Octet source at the pinned revision.

GitHub provides the Octet source at commit `49c0d3ec0c3cce50449dfad13800f5ed702e7ee1`.
The attempt checked out that commit at `/tmp/octet-git`.

The attempt downloaded the official `rustc-dev` components.

| Release | URL | SHA-256 |
| --- | --- | --- |
| 1.99.0 | `https://static.rust-lang.org/dist/2026-10-01/rustc-dev-1.99.0-aarch64-apple-darwin.tar.xz` | `b76bbcc8b11ce88c0528187bc78d5e9330323d015d3b5bd38af9322a44d526ff` |
| 1.99.1 | `https://static.rust-lang.org/dist/2026-10-15/rustc-dev-1.99.1-aarch64-apple-darwin.tar.xz` | `c89ef69fb6e7c4527bf585de2976940093323761493c1b7e08152b5a15f0c127` |

The attempt copied each component payload into the matching rustup toolchain library directory.
The 1.99.1 component lacks `libLLVM.dylib`.
The attempt copied `libLLVM.dylib` from the toolchain `lib` directory into `lib/rustlib/aarch64-apple-darwin/lib`.

## Commands

The attempt used these commands.

```
PY=/nix/store/8immk1bh2f5bf0zwa8hlbfqj9gbi09q4-python3-3.13.15/bin/python3
$PY validation/octet_facts/run.py collect lab runs/octet-facts-2026-11-30/baseline-1.99.0c --target aarch64-apple-darwin --rustc runs/octet-facts-2026-11-30/tools/rustc-1.99.0 --rustc-commit b940084d7eb6a299eb4bfeb8e34901bc051e7ac4
$PY validation/octet_facts/run.py collect lab runs/octet-facts-2026-11-30/candidate-1.99.1b --target aarch64-apple-darwin --rustc runs/octet-facts-2026-11-30/tools/rustc-1.99.1 --rustc-commit 58cf8f9c35b355199727627d07ae34a4e2846d67
$PY validation/octet_facts/run.py compare runs/octet-facts-2026-11-30/baseline-1.99.0c runs/octet-facts-2026-11-30/candidate-1.99.1b
```

Each rustc wrapper sets `RUSTC_BOOTSTRAP=1`.
Each rustc wrapper puts the devenv profile first on `PATH`.
The profile supplies clang 21.1.8 for the extractor link step.

The qualified comparison report is `evidence/comparison.json`.
It reports zero differences and a coverage count of eight observed facts for each side.

## Controls

The missing call control removes `fixture::inner::helper` from the `run` call list.
The report is `evidence/control-missing-call.json`.
It names one difference with key `direct-call:fixture::run->fixture::inner::helper`.
The candidate state is `missing`.
The report gives `qualified: false`.
The control carries the `fixture_control` label.

The omitted shard control removes `lab.stdout` from a candidate copy.
The report is `evidence/control-omitted-shard.json`.
The candidate outcome is `missing-shards`.
The missing shard list is `["fixture"]`.
The report gives `qualified: false`.

The unavailable collector control runs the Octet producer.
The source revision check succeeds at `49c0d3ec0c3cce50449dfad13800f5ed702e7ee1`.
The command stops at the missing runner.
The outcome is `unavailable`.
The detail is `required Octet executable is unavailable: /private/tmp/octet-git/target/debug/cargo-octet`.
The report is `evidence/control-unavailable-collector.json`.

That report assesses all eight facts as `not-assessed` and gives `qualified: false`.

## First missing prerequisite

The first missing Octet executable is `/tmp/octet-git/target/debug/cargo-octet`.
The Octet source tree expects the binary name `cargo-octet`.
The `octet-standards` executable and the Nickel executable are also absent.
The pinned build toolchain `nightly-2026-03-21` with `rustc-dev` is absent from the Nix store and from rustup.
The attempt does not build the Octet collector.
The Octet collector provides typed HIR facts and no optimized MIR call edge.

## Parser note

The real extractor prints a terminator span as `fixture.rs:3:9: 3:14`.
The retained receipt prints the same span as `3:14`.
The projection now reads both forms and uses the end point.
The normalization changes no expected fact.
The normalized span value is `[[3, 14], [4, 6]]` on both sides.

## Retained evidence

The `evidence/SHA256SUMS` file lists the digest of each retained file.

| File | Content |
| --- | --- |
| `evidence/baseline-1.99.0/lab.stdout` | Raw optimized MIR record for 1.99.0 |
| `evidence/baseline-1.99.0/capture.json` | Session, sysroot, tool, and raw digests for 1.99.0 |
| `evidence/candidate-1.99.1/lab.stdout` | Raw optimized MIR record for 1.99.1 |
| `evidence/candidate-1.99.1/capture.json` | Session, sysroot, tool, and raw digests for 1.99.1 |
| `evidence/unavailable-octet/capture.json` | Octet source identity and missing runner detail |
| `evidence/comparison.json` | Sorted qualified comparison report |
| `evidence/control-missing-call.json` | Missing call control report |
| `evidence/control-omitted-shard.json` | Omitted shard control report |
| `evidence/control-unavailable-collector.json` | Unavailable collector control report |

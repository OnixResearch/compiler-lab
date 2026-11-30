# Tasks

## Phase 1: Implementation

- [ ] [serial] Capture baseline receipts before feature edits. Repeat after the split and report deltas. r[profiles.baseline]
- [x] [serial] Gate optional dependencies and dispatch together. Expose compiled lanes and disabled profiles through help and capabilities. r[profiles.core]
- [x] [serial] Join tracked directories to CLI help and source handlers. Record unmatched commands and directories in both directions. r[profiles.inventory]

## Phase 2: Verification

- [ ] [serial] Compare paired samples and reject incompatible compiler, target, or cache states. r[profiles.baseline]
- [x] [serial] Exercise six lane families and four operations against their supported combinations. Cross-read old and new bundles under both profiles. r[profiles.core]
- [x] [serial] Reject missing inventory rows, invented runnable checks, and blocked-only receipts in core artifacts. r[profiles.inventory]

## Profile wiring

`Cargo.toml` keeps `spacewasm` and adds the optional `validation-schema` and `validation-verus` features.
`validation-verus` needs `validation-schema`.
The default feature set keeps every validation command.
A core build selects `--no-default-features`. It keeps `generate`, `run`, `reduce`, `replay`, and the CLIF, Rust, C, C++, Zig, and Wasm lanes.

`src/validation/mod.rs` gates five checks: `json-schema` needs `validation-schema`.
`oracle-matrix`, `repair`, `statement-audit`, and `verus-artifact` need `validation-verus`.
The help after-help block lists each absent check with its feature.

`src/capability.rs` reports the same split in `profiles`, `disabled_profiles`, and `disabled_wasm_mode`.
The matrix check rejects a table that differs from the dispatch.

`src/main.rs` rejects a disabled command before the argument parse.
It exits with code 2 and names the feature.

## Inventory

`nix/validation-inventory.py` joins the help text, the capability matrix, and every tracked `validation/` directory.
It records `core`, `optional`, `mixed`, `external`, or `unmatched` scope for each directory.
It runs each disabled command and needs exit code 2 with the feature name.
It records `replay_expectations` for each lane and the absent Wasm strategy.

`docs/cli-reference.md` records the core profile, the help and capability split, the disabled-command error, and the cross-profile bundle replay expectations.

## Local verification

`python3 nix/test-validation-inventory.py` passed seven tests.
The tests need no build and no external validation tool.
They cover help and capability agreement, a disabled-command refusal, replay expectations, missing rows, invented commands, a wrong feature, and a blocked receipt.

The full inventory needs a built executable:

```sh
python3 nix/validation-inventory.py target/debug/compiler-lab
```

A paired measurement needs two release builds on the same host.
The core binary passed CLIF, Rust, C, C++, Zig, and Wasm campaigns. Default and core replayed each other's bundles. Core reduced a default-generated masked C failure. A disabled command exited 2 with its feature name.

## Release measurement

A release build of commit `eae7a32b` failed to compile.
The first error is `error[E0432]: unresolved import serde_json::value::RawValue` at `src/lab/campaign_store.rs:9:5`.
The manifest at that commit gives no `serde_json` `raw_value` feature.
The source also names `validation::DISABLED_CHECKS`, `validation::disabled_checks_help`, and `Toolchain::resolve_with`.
The split commit adds these items.
The baseline tasks stay open.
The historical revision does not compile.
The reconstruction occurs after the split.

## Reconstructed baseline

The worktree at `28959f60` received one reverse patch for the core-profile gates.
The patch keeps the unrelated fixes in that commit.
The reverse patch is `validation/profile_measurements/reverse-gates.patch`.
The reconstructed default release compiled in 316.892 seconds.
The target directory held 1322633291 bytes.
The executable held 62175920 bytes.
The compiled package set has 256 packages and equals the split default set.
The resolved trees agree except for the worktree path.
The reconstructed bytes differ from the split default by less than 0.06 percent.
The host load1 reached 10.96 during the build.
The elapsed time is not comparable with the split samples.
The source is a reconstruction. It is not a historical commit.

The default profile at `28959f60` built in 204.599 seconds.
The target directory held 1322921891 bytes and the executable held 62210064 bytes.
The core profile built in 146.225 seconds.
The target directory held 928910578 bytes and the executable held 45961808 bytes.
The core profile removed 109 packages from a default set of 256 packages.
One cold sample exists for each split profile. A three-sample set did not run.

The exact commands, the host identity, the logs, and the package trees are in `validation/profile_measurements/report.json`.

# Tasks

## Phase 1: Implementation

- [x] [serial] Add an explicit candidate setup with pinned inputs, report contracts, and separate state roots to the Mantle adapter. r[mantle_dep.candidate]
- [x] [serial] Run the dependency edit, warm build, clean build, and direct Cargo reference. Capture the executed products and a replay record. r[mantle_dep.edited_product]

## Phase 2: Verification

- [x] [serial] Check exact producer selection, a wrong executable, and a prefetch-only result. Confirm that the baseline pin stays unchanged. r[mantle_dep.candidate]
- [ ] [serial] Run both revisions on the workspace. Substitute the old product for the edited warm product and check the mismatch evidence. r[mantle_dep.edited_product]

Seven controls passed. The native comparison needs the pinned Linux tools and a selected candidate revision with its report contract.

## Gate record

This record is from 2026-11-30 on Darwin arm64. The Cairn stays open.

### Source

The pinned source bundle is missing. `.tools/build-system-sources` is empty. `.tools/build-system-mantle` is missing.

The remote pins are available. Mantle commit `db98fd8bcf2d96614b8fe7f49ec131408b43018d` fetches as a commit. All 18 local source pins give HTTP 200 from the GitHub commit API, or 200 after a redirect. The two private prerequisite commits `951c27f59003cea9bfdb40ed4d89653d50fada1f` and `cc9e0fb611e75bb2d7f662435d1918653c93ce07` fetch from their pinned URLs. The source can be fetched.

The pin record is `src/validation/build_system/mantle-pins.json`. The pinned source NAR hash is `sha256-I1DYQE9kI1yVbI86sEYFglU/+lDRZEzOFrXtLnjY3hs=`.

### Candidate and contract profile

No document names a distinct candidate revision or report profile. Main said to use the pinned release as the candidate. The runner refuses that choice at four gates.

- `self.revision != pins["revision"]` fails (run.py lines 165-168).
- `profile["id"] != historical["id"]` fails for `compiler-lab-mantle-report-contracts-v1`.
- `baseline.source_hash != setup.source_hash` fails (run.py lines 541-543).
- `baseline.executable_hash != setup.executable_hash` fails.

The historical patch `nix/mantle-report-contracts.patch` matches its pin with SHA-256 `e3a4c8720193892db7883a4545a5425bb093e45b9d52b791167ba68a2f43ec66`. No candidate profile is present.

### Disk

The host has 5.7 GiB free on `/`. It had 9.3 GiB free when the check started. The Nix closure needs 11.11 GiB before extraction. The source bundle needs 658,934,620 bytes in 11,972 files. The disk gate fails.

`nix-store --gc` listed 651 dead paths with 3,212,564 KiB. The command failed with this error. No path was deleted.

```text
error: fchmodat "/nix/store/j3j3z5aap6z354nhwrm4pcvz3l4rj7qr-herdr-gpui-20260929.1/Applications/Herdr.app": Operation not permitted
0 store paths deleted, 0.0 KiB freed
```

`container system df` shows 7 images, 0 active, and 15.13 GB that can be deleted. I did not delete the images, because the layer cannot start.

### Host and runner

The host is Darwin arm64. The runner needs Linux x86_64 with bubblewrap and user namespaces (run.py line 537). The setup code records `unsupported: pinned interchange supports x86_64 Linux only` when the host is not Linux. The baseline setup receipt is missing. The baseline layer cannot start because the disk gate fails before the closure fetch.

The documented run command gives status `unavailable` for both roles. The baseline error is `baseline setup receipt is absent: /Users/brittonr/git/compiler-lab/.tools/build-system-mantle/setup.json`. The candidate error is `candidate setup receipt is absent: /Users/brittonr/git/compiler-lab/.tools/build-system-mantle/candidate/setup.json`. The receipt SHA-256 is `d536bf72f6e6bdbcb25369d6352aaa09b34f078e5c185921d178e3185ef89a0e`.

### Next action

A Linux x86_64 host with 11.11 GiB free for the closure and the source bundle can start the baseline. A distinct candidate revision with its own report profile can pass the four candidate gates.

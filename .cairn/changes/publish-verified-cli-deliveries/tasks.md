# Tasks

## Phase 1: Implementation

- [x] [serial] Add two explicit compiler jobs independent of directory overrides. r[deliveries.toolchain]
- [x] [serial] Inventory dynamic libraries and external tools per archive. Publish target-specific installation instructions and checksum manifests. r[deliveries.native]
- [x] [serial] Pin the base by digest and compiler packages by version and checksum. Record final image digest and supported commands. r[deliveries.image]

## Phase 2: Verification

- [ ] [serial] Check both receipts and reject lock drift. r[deliveries.toolchain]
- [ ] [serial] Test downloaded bytes on both platform floors without build caches. r[deliveries.native]
- [ ] [serial] Check version output and compile or execute each advertised lane without host mounts. r[deliveries.image]

Four local controls checked archive and image identity refusals.
Both OCI base pins passed the local pin check.
No hosted archive, image, or publication job ran.

## Receipt contents

`nix/delivery-native.py pack` writes one archive for each target.
The archive holds `bin/compiler-lab`, `INSTALL.txt`, both license files, `core/case.json`, `core/config.json`, and `delivery.json`.
`delivery.json` records the target, revision, run, version, profile, minimum runtime, build host, executable SHA-256, `Cargo.lock` SHA-256, `rustc -Vv` output, and loader evidence.
`INSTALL.txt` holds the target commands.
`SHA256SUMS` holds one line for the archive.

The Linux archive needs Ubuntu 22.04 and glibc 2.35.
The macOS archive needs macOS 15.

`nix/delivery-image/pins.json` pins the gcc and node images by index, manifest, and config digest.
The Dockerfile names each image by tag and manifest digest.
`nix/delivery-image/verify.py pins` checks the registry data and the Dockerfile text.

`nix/delivery-locked.sh` records the Cargo lock digest before the build and after the build.
The two digests must agree. A lock change fails the job.

## Documentation

`docs/releasing.md` records the archive members, the checksum manifest form, the base image digest policy, the lock-drift check, the clean-host check list, and the hosted-runner gates.
The image probes cover C, C++, and JavaScript only.
The Rust, Zig, CLIF, and Wasm lanes stay host prerequisites for this image.

## Later verification

```sh
bash nix/delivery-locked.sh test 1.99.0 "$RUNNER_TEMP/rust-receipt"
bash nix/delivery-locked.sh test stable "$RUNNER_TEMP/rust-receipt"
python3 nix/test-delivery.py
python3 nix/delivery-native.py controls --target x86_64-unknown-linux-gnu --version 0.1.1 --revision "$GITHUB_SHA" --run local --input native
python3 nix/delivery-image/verify.py pins
```

`nix/test-delivery.py` needs `DELIVERY_CLI` for its core fixture test.
The hosted jobs in `.github/workflows/publish-verified-cli-deliveries.yml` remain the acceptance check for the two native floors and the image probes.
A local control result is not a hosted result.

## Hosted attempt

[PR 286](https://github.com/OnixResearch/compiler-lab/pull/286) holds the delivery branch.
The delivery workflow dispatch created run `46511295016`.
The Rust minimum and stable jobs failed before step 1.
The annotation states that recent account payments failed or the spending limit needs an increase.
The archive and image jobs did not start.
No hosted archive or image result exists.

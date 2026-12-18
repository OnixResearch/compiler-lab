# Linux target adapter attempt

## Resolution

An 8 GiB container `linux-adapter` completed the build. The adapter passed on all three guests. See `validation/target_runners/linux-adapter.md`. The text below records the 1 GiB blocker only.

## Outcome

The build of HEAD `f6c957e9` for Linux did not finish. No `compiler-lab` ELF exists. The target adapter did not run on any guest. The first unmet gate is the Linux build.

## Container

| Item | Value |
| --- | --- |
| Runtime | `/run/current-system/sw/bin/container` |
| Container | `qemu-lab` |
| Image | `docker.io/library/ubuntu:24.04`, index digest `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b` |
| Platform | `linux/arm64` |
| CPUs | 4 |
| Memory | 1 GiB, no swap |
| Source | `/work/compiler-lab`, from `/tmp/qemu-work/compiler-lab` |
| Target directory | `/work/linux-lab` |
| Build log | `/work/linux-build.log` |

The container holds rustc `1.99.0 (b940084d7 2026-09-28)`, host `aarch64-unknown-linux-gnu`, LLVM 23.1.1. It holds cargo 1.99.0. It holds the three target libraries: `aarch64-unknown-linux-gnu`, `riscv64gc-unknown-linux-gnu`, and `s390x-unknown-linux-gnu`. It holds the riscv64 and s390x guest roots under `/opt/guest`. It holds QEMU 8.2.2 and GCC 13.3.0.

## Commands

```
container exec qemu-lab /bin/sh -c '\
  export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH \
         CARGO_TARGET_DIR=/work/linux-lab CARGO_BUILD_JOBS=1; \
  cd /work/compiler-lab && cargo build --release'
```

The source copy includes the `OpenOptionsExt` fix in `src/native_candidate/linux.rs`, sha256 `ea52d69af0e31e32157d9bdabc9e5d6948d51eb1b1888940a6b0134d5ca1d0e5`. The lock file `Cargo.lock` has sha256 `ccfb78423b5e5e95d56217f4753fe886b9918a17283f36855aed65196777ca6d`.

## First error

Cargo stopped at line 338 of the log, at 17:40 host time. The log names no compiler diagnostic. The build ran for 14 minutes. An earlier run in the same container used 30 minutes and reached the same crate.

```
error: could not compile `cranelift-codegen` (lib)

Caused by:
  process didn't exit successfully: `/opt/rustup/toolchains/1.99.0-aarch64-unknown-linux-gnu/bin/rustc --crate-name cranelift_codegen ... -C opt-level=3 ...`
```

The rustc child process stopped without a diagnostic. The container memory limit is 1 GiB. `MemTotal` reports 1,138,820 kB and `MemAvailable` reports 1,035,108 kB after the stop. The log gives no exit signal, so this report names memory pressure as the probable cause, not a proved cause. The first proved fact is the missing diagnostic for the rustc child.

## Partial state

The target directory holds 307 MiB. It holds 370 `.fingerprint` records and 216 `deps` entries. It does not hold `release/compiler-lab`. The retained log and rustc record are:

| File | sha256 |
| --- | --- |
| `validation/target_runners/linux/linux-build.log` | `dd70f160820f0ceef190f55602ac4e9fc16e2c058b0b4ec34c5888dd9b42df76` |
| `validation/target_runners/linux/rustc-info.json` | `9dd792d4ee1cde2444ce12994a0c8f1d71652c822b3b3d9d215fbfae9dc7196b` |

## Constraints observed

The build stayed inside the Linux container. The binary hash is absent because no binary exists. The host free space stayed above 1 GiB. The run created no commit and no history change.

## Next step

Build HEAD on a Linux AArch64 host or container with at least 8 GiB of memory. Keep `CARGO_BUILD_JOBS=1`. Then run the five saved-case checks with the retained case and manifest. Do not substitute the old `/nix/store/2lh8yrzfizwnjaws27kfzjwqyy7pszlh-compiler-lab-0.1.0` binary. It has no saved-case CLI strings.

# Linux target adapter

## Outcome

The Linux build of HEAD `f6c957e9` finished. The target adapter ran one saved scalar case on three emulated guests. All three runs passed for the reference and the candidate roles. The guests use emulation, not native hardware. `native_hardware_proof` stays false.

## Container

| Item | Value |
| --- | --- |
| Runtime | `/run/current-system/sw/bin/container` |
| Container | `linux-adapter` |
| Image | `docker.io/library/ubuntu:24.04`, index digest `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b` |
| Platform | `linux/arm64`, 4 CPUs, 8 GiB memory |
| Rust | `rustc 1.99.0 (b940084d7 2026-09-28)`, host `aarch64-unknown-linux-gnu`, LLVM 23.1.1 |
| Cargo | `cargo 1.99.0 (5f94df478 2026-08-27)` |
| Targets | `aarch64-unknown-linux-gnu`, `riscv64gc-unknown-linux-gnu`, `s390x-unknown-linux-gnu` |
| Host free space | 2.8 GiB after the runs, above the 1 GiB floor |

## Build

The source was `/work/compiler-lab`, from `/tmp/qemu-work/compiler-lab`. The copy lacked `src/validation/target`. I restored that directory from a HEAD archive. The `OpenOptionsExt` line in `src/native_candidate/linux.rs` matches HEAD, sha256 `ea52d69af0e31e32157d9bdabc9e5d6948d51eb1b1888940a6b0134d5ca1d0e5`. `Cargo.lock` sha256 is `ccfb78423b5e5e95d56217f4753fe886b9918a17283f36855aed65196777ca6d`.

```
export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo RUSTUP_TOOLCHAIN=1.99.0-aarch64-unknown-linux-gnu
cd /work/compiler-lab
CARGO_TARGET_DIR=/work/linux-lab CARGO_BUILD_JOBS=1 cargo build --release --offline
```

The build finished in 2 minutes 47 seconds at the final crate. The target directory reused the 347 MiB partial from `qemu-lab`. An earlier 1 GiB container stopped at `cranelift-codegen`. The 8 GiB container passed that crate.

| Binary | Value |
| --- | --- |
| Path | `/tmp/qemu-work/linux-lab/compiler-lab` |
| SHA-256 | `18e3301894dc37552a6f2b673746d5500ca5e381678293ed0491f1b2c425a2cb` |
| Size | 68,416,560 bytes |
| Format | ELF64, little-endian, `aarch64` |

## Adapter runs

The adapter read the retained case and the three frozen manifests in `/work/manifests`. Each command used `--mode emulator`, the pinned sysroot, the pinned linker, the pinned runner, and the five runner arguments from the manifest.

```
compiler-lab validate target --out <out> --case /work/case.json \
  --target-manifest /work/manifests/<target>.json --target <triple> --mode emulator \
  --sysroot /opt/rustup/toolchains/1.99.0-aarch64-unknown-linux-gnu \
  --linker /opt/linker/<guest>/bin/cc --runner /opt/runner/<guest>/bin/qemu-<arch> \
  --runner-arg=-cpu --runner-arg=<cpu> --runner-arg=-L --runner-arg=/opt/guest/min-<guest> \
  --runner-arg={binary}
```

| Target | CPU | Roles | Rows | Witness | Outcome |
| --- | --- | --- | --- | --- | --- |
| `aarch64-unknown-linux-gnu` | `cortex-a72` | reference and candidate | 5 of 5 each | `0x67452301` | pass |
| `riscv64gc-unknown-linux-gnu` | `rv64` | reference and candidate | 5 of 5 each | `0x67452301` | pass |
| `s390x-unknown-linux-gnu` | `max` | reference and candidate | 5 of 5 each | `0x01234567` | pass |

Every stage from `manifest` to `endian-candidate` passed. The raw reports and command archives are in `validation/target_runners/linux/receipts/`.

## Controls

| Control | Result | Report |
| --- | --- | --- |
| Compile only | `unverified`. Both artifacts link and pass the ELF check. No guest process starts. | `receipts/control-compile-only` |
| Absent runner | `unavailable` at `runner-closure`. Compilation stays proved. | `receipts/control-absent-runner2` |
| Timeout | `timeout` at `build-reference` and `build-candidate` with a 10 ms limit. This tests the harness limit, not a guest hang. | `receipts/control-timeout` |
| Endian negative | `fail` at `endian-reference` and `endian-candidate`. The model stages pass and the witness is `0x67452301` against the s390x value `0x01234567`. | `receipts/control-endian` |
| Wrong output | The adapter has no switch for a wrong row. The retained QEMU matrix holds this control in `validation/target_runners/qemu/aarch64-wrong-candidate`. | n/a |

The two cross guests first failed at link time because the container lacked the riscv64 and s390x GCC drivers. I copied the pinned cross toolchains and the LTO plugins from `qemu-lab`. The next runs passed.

## First unmet gate

The adapter proves compile and execute stages for all three guests. It does not prove a wrong-output row or a guest timeout. Those checks need a hand-built driver. They stay separate from the adapter receipt. Native hardware proof stays absent.

## Retained files

- `validation/target_runners/linux/summary.json`
- `validation/target_runners/linux/receipts/aarch64-1/`
- `validation/target_runners/linux/receipts/riscv64-3/`
- `validation/target_runners/linux/receipts/s390x-3/`
- `validation/target_runners/linux/receipts/control-compile-only/`
- `validation/target_runners/linux/receipts/control-absent-runner2/`
- `validation/target_runners/linux/receipts/control-endian/`
- `validation/target_runners/linux/receipts/control-timeout/`
- `validation/target_runners/linux/inputs/case.json`
- `validation/target_runners/linux/inputs/aarch64.json`
- `validation/target_runners/linux/inputs/riscv64.json`
- `validation/target_runners/linux/inputs/s390x.json`
- `validation/target_runners/linux/linux-build.log` and `rustc-info.json` (1 GiB failure)
- `validation/target_runners/linux/partial-state.txt`
- The ELF stays at `/tmp/qemu-work/linux-lab/compiler-lab`.

The run made no commit and no history change.

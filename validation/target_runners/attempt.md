# QEMU target attempt

## Outcome

The Apple container runtime started and ran Linux arm64 guests. Three emulated guest profiles ran one saved scalar case. All guest runs returned the oracle rows. The run-time witness separated s390x from the two little-endian guests.

The target adapter ran on all three guests. The Linux binary from HEAD `f6c957e9` passed 25 stages per target. No gate remains for the emulated guest matrix. `native_hardware_proof` stays false.

## Container path

Command `container system start` exited 0. Command `container system status` reports that the apiserver did not register with launchd. Guest execution works.

Command `container run --rm ubuntu:24.04 uname -m` printed `aarch64` and exited 0.

The first image pull had no platform filter. The pull unpacked four architectures and left 186 MiB free. Command `container image rm ubuntu:24.04` reclaimed 7.71 GB. The pinned pull with `--platform linux/arm64` used 1.2 GB. The image index digest is `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`.

The first crate build ran in `qemu-lab` with 1 GiB of memory. Cargo stopped at `cranelift-codegen`. The record is in `attempt-linux-adapter.md`. The second build ran in container `linux-adapter` with 8 GiB of memory. It produced the adapter binary.

## Tool pins

| Item | Pin |
| --- | --- |
| QEMU | `8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.18)` |
| GCC | `13.3.0 (Ubuntu 13.3.0-6ubuntu2~24.04.1)` |
| rustc | `1.99.0 (b940084d7 2026-09-28)`, host `aarch64-unknown-linux-gnu`, LLVM 23.1.1 |
| compiler-lab | `0.1.1`, sha256 `18e3301894dc37552a6f2b673746d5500ca5e381678293ed0491f1b2c425a2cb`, 68,416,560 bytes |
| riscv64 guest | Ubuntu base `24.04.5`, tar sha256 `651c516f291259ec913caa1efd0cfff738cd223adfc6617c884f07af487f08cf` |
| s390x guest | Ubuntu base `24.04.5`, tar sha256 `ff7b80afc4b92608c4580be7a7a69b0042c276c6c6d6095fc6b84bb2ce9d2bb8` |
| aarch64 loader | `/lib/ld-linux-aarch64.so.1`, sha256 `124e3f166bdc0be365eaa6dc59e415b876b0841a40463edd1b0e084b518bb7cd` |
| riscv64 loader | `/lib/ld-linux-riscv64-lp64d.so.1`, sha256 `8cb83cd270c8d8990822f278333f7b2bc1b03c8ab23cd7888728a4dc825dca85` |
| s390x loader | `/lib/ld64.so.1`, sha256 `908d4eb2ccb67649acb7f6b6c5ff6ee7028b3cbd4b01e7074ff37045a5bc5634` |

## Adapter run

The binary is `/tmp/qemu-work/linux-lab/compiler-lab` on the host. The container path is `/work/linux-lab/compiler-lab`. The sender hash and the computed hash agree.

Each target ran with mode `emulator`, the saved case, the frozen manifest, the Rust sysroot, the linker entry point, and the pinned QEMU. The adapter passed five runner arguments.

| Target | Adapter outcome | Stages | Witness | Rows |
| --- | --- | --- | --- | --- |
| `aarch64-unknown-linux-gnu` | pass | 25 of 25 | `0x67452301` | 5 of 5 in both roles |
| `riscv64gc-unknown-linux-gnu` | pass | 25 of 25 | `0x67452301` | 5 of 5 in both roles |
| `s390x-unknown-linux-gnu` | pass | 25 of 25 | `0x01234567` | 5 of 5 in both roles |

The receipts are `validation/target_runners/qemu/adapter/matrix-<target>-1.report.json`. Each receipt holds `evidence_mode: emulator`, `native_hardware_proof: false`, and the two artifact blake3 hashes.

## Adapter controls

- Compile only: the adapter linked two artifacts for aarch64. `compilation_proved` is true. `execution_proved` is false. The outcome is `unverified`.
- Endian negative control: the adapter ran the s390x target with a little-endian witness decoder. Both roles returned the oracle rows and witness `0x67452301`. The report detail reads "Expected witness 0x01234567, observed 0x67452301." The outcome is `fail` as designed.

## Probe matrix

The earlier QEMU-level probe ran the same case with a hand-written driver.

| Target | Runner and CPU | Guest root | Witness | Rows |
| --- | --- | --- | --- | --- |
| `aarch64-unknown-linux-gnu` | `qemu-aarch64-static -cpu cortex-a72` | `/` | `0x67452301` | 5 of 5 for both roles |
| `riscv64gc-unknown-linux-gnu` | `qemu-riscv64-static -cpu rv64` | `/opt/guest/riscv64` | `0x67452301` | 5 of 5 for both roles |
| `s390x-unknown-linux-gnu` | `qemu-s390x-static -cpu max` | `/opt/guest/s390x` | `0x01234567` | 5 of 5 for both roles |

Every process exited 0. Every ELF pair has the profile machine, byte order, and interpreter. The receipt `qemu_guest_matrix.json` holds the hashes and the raw rows.

## Probe controls

- Compile only: six artifacts linked. No guest process ran. Execution stays unproved.
- Wrong output: both roles returned row 0 as `16766776186756310187`. The oracle row is `16766776186756310186`. The oracle comparison fails at row 0.
- Absent runner: exit 127 with "not found". The stage is unavailable.
- Timeout: exit 124 with no decoded output.
- Endian control: the s390x little-endian decoder returned witness `0x67452301`. The scalar rows still match. The endian stage fails.

## Gates and limits

The adapter needs a Linux binary from HEAD. The first build failed under a 1 GiB memory limit. The second build passed with 8 GiB of memory. The old store binary remains unusable. It has no saved-case strings.

The linker closure entry point is a wrapper. The wrapper runs the distribution GCC outside the tree. The tree hash covers the wrapper only. This limits the pin strength for the linker. The Rust, guest, and runner trees hold their real content.

The matrix supplies emulated guest evidence only. `native_hardware_proof` stays false.

## Reproduction

```
container create --name qemu-lab -v /tmp/qemu-work:/work ubuntu:24.04 sleep infinity
container start qemu-lab
container exec qemu-lab sh /work/build.sh
container exec qemu-lab sh /work/run.sh
```

The adapter command for aarch64 is:

```
/work/linux-lab/compiler-lab validate target --out /work/runs/matrix-aarch64-1 \
  --min-free-mib=0 --mode emulator --target aarch64-unknown-linux-gnu \
  --case /work/case.json --target-manifest /work/manifests/aarch64.json \
  --sysroot /opt/rustup/toolchains/1.99.0-aarch64-unknown-linux-gnu \
  --linker /opt/linker/aarch64/bin/cc --runner /opt/runner/aarch64/bin/qemu-aarch64 \
  --runner-arg=-cpu --runner-arg=cortex-a72 --runner-arg=-L \
  --runner-arg=/opt/guest/min-aarch64 --runner-arg={binary}
```

## Retained files

- `validation/target_runners/qemu/adapter/` holds the three matrix receipts, the two control receipts, and the request records.
- `validation/target_runners/qemu/` holds the case, the four driver sources, the build and run scripts, the probe receipts, the stdout and status files, and the ELF headers.
- `validation/target_runners/linux/` holds the first build log and the rustc record.
- `validation/target_runners/attempt-linux-adapter.md` holds the first build report.

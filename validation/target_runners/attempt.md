# QEMU target attempt

## Outcome

The Apple container runtime started and ran a Linux arm64 guest. Three emulated guest profiles ran one saved scalar case. All six guest runs returned the oracle rows. The run-time witness separated s390x from the two little-endian guests.

The target adapter did not run. No adapter receipt exists. The first unmet gate is a Linux compiler-lab binary from HEAD.

## Container path

Command `container system start` exited 0. Command `container system status` reports that the apiserver did not register with launchd. Guest execution works.

Command `container run --rm ubuntu:24.04 uname -m` printed `aarch64` and exited 0.

The first image pull had no platform filter. The pull unpacked four architectures and left 186 MiB free. Command `container image rm ubuntu:24.04` reclaimed 7.71 GB. The pinned pull with `--platform linux/arm64` used 1.2 GB. The image index digest is `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`.

## Tool pins

| Item | Pin |
| --- | --- |
| QEMU | `8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.18)` |
| GCC | `13.3.0 (Ubuntu 13.3.0-6ubuntu2~24.04.1)` |
| rustc | `1.99.0 (b940084d7 2026-09-28)`, host `aarch64-unknown-linux-gnu`, LLVM 23.1.1 |
| riscv64 guest | Ubuntu base `24.04.5`, tar sha256 `651c516f291259ec913caa1efd0cfff738cd223adfc6617c884f07af487f08cf` |
| s390x guest | Ubuntu base `24.04.5`, tar sha256 `ff7b80afc4b92608c4580be7a7a69b0042c276c6c6d6095fc6b84bb2ce9d2bb8` |
| aarch64 loader | `/lib/ld-linux-aarch64.so.1`, sha256 `124e3f166bdc0be365eaa6dc59e415b876b0841a40463edd1b0e084b518bb7cd` |
| riscv64 loader | `/lib/ld-linux-riscv64-lp64d.so.1`, sha256 `8cb83cd270c8d8990822f278333f7b2bc1b03c8ab23cd7888728a4dc825dca85` |
| s390x loader | `/lib/ld64.so.1`, sha256 `908d4eb2ccb67649acb7f6b6c5ff6ee7028b3cbd4b01e7074ff37045a5bc5634` |

## Matrix

| Target | Runner and CPU | Guest root | Witness | Rows |
| --- | --- | --- | --- | --- |
| `aarch64-unknown-linux-gnu` | `qemu-aarch64-static -cpu cortex-a72` | `/` | `0x67452301` | 5 of 5 for both roles |
| `riscv64gc-unknown-linux-gnu` | `qemu-riscv64-static -cpu rv64` | `/opt/guest/riscv64` | `0x67452301` | 5 of 5 for both roles |
| `s390x-unknown-linux-gnu` | `qemu-s390x-static -cpu max` | `/opt/guest/s390x` | `0x01234567` | 5 of 5 for both roles |

Every process exited 0. Every ELF pair has the profile machine, byte order, and interpreter. The receipt `qemu_guest_matrix.json` holds the hashes and the raw rows.

## Controls

- Compile only: six artifacts linked. No guest process ran. Execution stays unproved.
- Wrong output: both roles returned row 0 as `16766776186756310187`. The oracle row is `16766776186756310186`. The oracle comparison fails at row 0.
- Absent runner: exit 127 with "not found". The stage is unavailable.
- Timeout: exit 124 with no decoded output.
- Endian control: the s390x little-endian decoder returned witness `0x67452301`. The scalar rows still match. The endian stage fails.

## First unmet gate

The Cairn task needs `compiler-lab validate target --case ... --target-manifest ...`. That command needs a Linux binary built from HEAD `f6c957e9`.

- `target/release/compiler-lab` is a Mach-O arm64 binary.
- The only Linux ELF binary is `/nix/store/2lh8yrzfizwnjaws27kfzjwqyy7pszlh-compiler-lab-0.1.0`.
- Its content lacks the strings `target-manifest.json` and `saved-target.rs`.
- The binary predates the saved-case support.
- The task contract forbids a compiler-lab crate build.

The matrix supplies emulated guest evidence only. It does not replace an adapter receipt. `native_hardware_proof` stays false.

## Reproduction

```
container create --name qemu-lab -v /tmp/qemu-work:/work ubuntu:24.04 sleep infinity
container start qemu-lab
container exec qemu-lab sh /work/build.sh
container exec qemu-lab sh /work/run.sh
```

The build script uses `rustc --target ... -C linker=cc|riscv64-linux-gnu-gcc|s390x-linux-gnu-gcc`. The run script passes the four witness bytes `01 23 45 67` as argv[1].

## Retained files

`validation/target_runners/qemu/` holds the case, the four driver sources, the build and run scripts, the receipts, the stdout and status files, and the ELF headers.

#!/bin/sh
set -eu
export PATH=/opt/cargo/bin:$PATH
export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
OUT=/work/out
mkdir -p "$OUT"
rustc -vV > "$OUT/rustc-version.txt"
for a in aarch64 riscv64 s390x; do
  case "$a" in
    aarch64) target=aarch64-unknown-linux-gnu; linker=cc ;;
    riscv64) target=riscv64gc-unknown-linux-gnu; linker=riscv64-linux-gnu-gcc ;;
    s390x) target=s390x-unknown-linux-gnu; linker=s390x-linux-gnu-gcc ;;
  esac
  for role in reference candidate; do
    if [ "$role" = reference ]; then opt=0; else opt=2; fi
    rustc /work/driver.rs --edition=2021 --crate-name saved_target \
      --target "$target" --sysroot "$(rustc --print sysroot)" \
      -C panic=abort -C codegen-units=1 -C debuginfo=0 -C "opt-level=$opt" \
      -C "linker=$linker" -o "$OUT/$a-$role.bin" 2> "$OUT/$a-$role.build.log"
    printf '%s %s %s\n' "$a" "$role" "$?" >> "$OUT/build-status.txt"
  done
done
rustc /work/driver-le.rs --edition=2021 --crate-name saved_target --target s390x-unknown-linux-gnu \
  -C panic=abort -C codegen-units=1 -C debuginfo=0 -C opt-level=2 -C linker=s390x-linux-gnu-gcc \
  -o "$OUT/s390x-endian-negative.bin" 2> "$OUT/s390x-endian-negative.build.log"
rustc /work/driver-wrong.rs --edition=2021 --crate-name saved_target --target aarch64-unknown-linux-gnu \
  -C panic=abort -C codegen-units=1 -C debuginfo=0 -C opt-level=2 -C linker=cc \
  -o "$OUT/aarch64-wrong.bin" 2> "$OUT/aarch64-wrong.build.log"
rustc /work/driver-hang.rs --edition=2021 --crate-name saved_target --target riscv64gc-unknown-linux-gnu \
  -C panic=abort -C codegen-units=1 -C debuginfo=0 -C opt-level=0 -C linker=riscv64-linux-gnu-gcc \
  -o "$OUT/riscv64-hang.bin" 2> "$OUT/riscv64-hang.build.log"
ls -l "$OUT"

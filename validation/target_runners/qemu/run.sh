#!/bin/sh
set -u
OUT=/work/out
W=$(printf '\001\043\105\147')
if [ ${#W} -ne 4 ]; then echo "witness length fault" > "$OUT/witness-fault.txt"; exit 9; fi
run() {
  name=$1; shift
  "$@" > "$OUT/$name.stdout" 2> "$OUT/$name.stderr"
  echo "$?" > "$OUT/$name.status"
}
elf() {
  name=$1; file=$2
  readelf -h "$file" > "$OUT/$name.elf-header.txt" 2>&1
  readelf -l "$file" 2>/dev/null | grep -i interpreter > "$OUT/$name.elf-interp.txt" 2>&1
}
for a in aarch64 riscv64 s390x; do
  for role in reference candidate; do
    elf "$a-$role" "$OUT/$a-$role.bin"
  done
done
elf aarch64-wrong "$OUT/aarch64-wrong.bin"
elf s390x-endian-negative "$OUT/s390x-endian-negative.bin"
run aarch64-reference qemu-aarch64-static -cpu cortex-a72 -L / "$OUT/aarch64-reference.bin" "$W"
run aarch64-candidate qemu-aarch64-static -cpu cortex-a72 -L / "$OUT/aarch64-candidate.bin" "$W"
run riscv64-reference qemu-riscv64-static -cpu rv64 -L /opt/guest/riscv64 "$OUT/riscv64-reference.bin" "$W"
run riscv64-candidate qemu-riscv64-static -cpu rv64 -L /opt/guest/riscv64 "$OUT/riscv64-candidate.bin" "$W"
run s390x-reference qemu-s390x-static -cpu max -L /opt/guest/s390x "$OUT/s390x-reference.bin" "$W"
run s390x-candidate qemu-s390x-static -cpu max -L /opt/guest/s390x "$OUT/s390x-candidate.bin" "$W"
run aarch64-wrong qemu-aarch64-static -cpu cortex-a72 -L / "$OUT/aarch64-wrong.bin" "$W"
run s390x-endian-negative qemu-s390x-static -cpu max -L /opt/guest/s390x "$OUT/s390x-endian-negative.bin" "$W"
run absent-runner /work/out/qemu-absent-runner --version
timeout -k 1 3 qemu-riscv64-static -cpu rv64 -L /opt/guest/riscv64 "$OUT/riscv64-hang.bin" "$W" > "$OUT/timeout.stdout" 2> "$OUT/timeout.stderr"
echo "$?" > "$OUT/timeout.status"
echo done

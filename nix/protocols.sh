#!/usr/bin/env bash
set -euo pipefail

cargo build --locked --target-dir target
mkdir -p runs
protocol_root=$(mktemp -d "$PWD/runs/protocols.XXXXXX")
lab="$PWD/target/debug/compiler-lab"
printf 'Protocol evidence: %s\n' "$protocol_root"

for check in lifecycle repair-protocol cache-protocol revisions; do
  "$lab" validate "$check" --check-lifecycle \
    --timeout-ms 30000 --max-storage-mib 512 --min-free-mib 128 \
    --out "$protocol_root/$check"
done

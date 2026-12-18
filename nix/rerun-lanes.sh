#!/usr/bin/env bash
# Run the differential lanes from pinned tools only.
#
# Usage: nix/rerun-lanes.sh [cases]
# The first run pins the tools. Later runs verify the same package outputs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="$ROOT/.tools/lane-tools"
CASES="${1:-3}"
case "$CASES" in
    '' | *[!0-9]*)
        echo "Usage: nix/rerun-lanes.sh [cases]" >&2
        echo "The case count must be a positive integer. Got: $CASES" >&2
        exit 2
        ;;
esac
if [ "$CASES" -lt 1 ]; then
    echo "Usage: nix/rerun-lanes.sh [cases]" >&2
    echo "The case count must be at least one. Got: $CASES" >&2
    exit 2
fi
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT="$ROOT/runs/lanes-rerun-$STAMP"

PATH="$(python3 "$ROOT/nix/setup-lane-tools.py" --runner-path \
    cargo rustc iverilog vvp verilator souffle swipl scryer-prolog tpl csc csi make python3)"
export PATH

# Use Cargo's executable path even if the target directory or native target triple changes.
BINARY="$(cargo build --locked --manifest-path "$ROOT/Cargo.toml" --bin compiler-lab \
    --message-format=json-render-diagnostics | python3 "$ROOT/nix/lane-cli-path.py")"
printf 'CLI: %s\n' "$BINARY"

mkdir -p "$OUT"
# Keep the resolved tool identities beside the reports that used them.
cp "$STATE/manifest.json" "$OUT/manifest.json"
status=0
for entry in verilog:53 datalog:54 prolog:55 chicken:56; do
    lane="${entry%:*}"
    seed="${entry#*:}"
    if "$BINARY" run --lane "$lane" --cases "$CASES" --size 4 --seed "$seed" \
        --timeout-ms 900000 --out "$OUT/$lane" >"$OUT/$lane.log" 2>&1; then
        printf '%s: pass\n' "$lane"
    else
        printf '%s: fail, see %s\n' "$lane" "$OUT/$lane.log"
        status=1
    fi
done
printf 'Report: %s\n' "$OUT"
exit "$status"

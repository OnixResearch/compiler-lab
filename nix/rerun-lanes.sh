#!/usr/bin/env bash
# Run the differential lanes from pinned tools only.
#
# Usage: nix/rerun-lanes.sh [cases]
# The command needs python3 nix/setup-lane-tools.py to have run once.
# It builds no PATH entry from a dev shell, so a run cannot lose a tool to nix gc.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="$ROOT/.tools/lane-tools"
CASES="${1:-3}"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT="$ROOT/runs/lanes-rerun-$STAMP"
LANES=(verilog datalog prolog chicken)
BINARY="$ROOT/target/debug/compiler-lab"

if [ ! -f "$STATE/manifest.json" ]; then
    python3 "$ROOT/nix/setup-lane-tools.py"
fi
# Always build, so a rerun never measures the binary from before an edit.
cargo build --locked --manifest-path "$ROOT/Cargo.toml"

PINNED_PATH=""
for link in "$STATE"/*/; do
    if [ -x "$link/bin" ] || [ -d "$link/bin" ]; then
        PINNED_PATH="$PINNED_PATH${PINNED_PATH:+:}$link/bin"
    fi
done
export PATH="$PINNED_PATH:/usr/bin:/bin:/usr/sbin:/sbin"
mkdir -p "$OUT"

# Every lane tool must resolve to a pinned out-link, or the run needs a dev shell.
for tool in iverilog vvp verilator souffle swipl scryer-prolog tpl csc csi make python3; do
    resolved="$(command -v "$tool" || true)"
    case "$resolved" in
        "$STATE"/*) ;;
        *) printf '%s resolves outside the pinned tools: %s\n' "$tool" "${resolved:-absent}"; exit 1 ;;
    esac
done

status=0
for lane in "${LANES[@]}"; do
    case "$lane" in
        verilog) seed=53 ;;
        datalog) seed=54 ;;
        prolog) seed=55 ;;
        chicken) seed=56 ;;
    esac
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

#!/usr/bin/env bash
# Run the language boundary suite from pinned tools only.
#
# Usage: nix/rerun-boundary.sh [extra cargo test arguments]
# The suite takes about 18 minutes, since every case runs on every language path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="$ROOT/.tools/lane-tools"

if [ -f "$STATE/manifest.json" ]; then
    # A drift between the out-links and the manifest would spoil the evidence.
    python3 "$ROOT/nix/setup-lane-tools.py" --verify
else
    python3 "$ROOT/nix/setup-lane-tools.py"
fi

PINNED_PATH=""
for link in "$STATE"/*/; do
    if [ -d "$link/bin" ]; then
        PINNED_PATH="$PINNED_PATH${PINNED_PATH:+:}$link/bin"
    fi
done
export PATH="$PINNED_PATH:/usr/bin:/bin:/usr/sbin:/sbin"

# Every language tool must resolve to a pinned out-link, or the suite needs a dev shell.
for tool in swiftc kotlinc java javac zig go ocamlopt coqc fstar.exe ghc node gcc clang bend \
    iverilog vvp verilator souffle swipl scryer-prolog tpl csc csi make python3; do
    resolved="$(command -v "$tool" || true)"
    case "$resolved" in
        "$STATE"/*) ;;
        *) printf '%s resolves outside the pinned tools: %s\n' "$tool" "${resolved:-absent}"; exit 1 ;;
    esac
done

# Always build, so a rerun never measures the binary from before an edit.
cargo build --locked --manifest-path "$ROOT/Cargo.toml"
mkdir -p "$ROOT/runs"
# Keep the resolved tool identities beside the reports that used them.
cp "$STATE/manifest.json" "$ROOT/runs/boundary-manifest.json"
cargo test --locked --test source_languages -- --ignored "$@"

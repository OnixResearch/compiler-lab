#!/usr/bin/env bash
# Run the language boundary suite from pinned tools only.
#
# Usage: nix/rerun-boundary.sh [test harness arguments]
# The suite takes about 18 minutes, since every case runs on every language path.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="$ROOT/.tools/lane-tools"

PATH="$(python3 "$ROOT/nix/setup-lane-tools.py" --runner-path \
    cargo rustc swiftc kotlinc java javac zig go ocamlopt ocamlfind coqc fstar.exe ghc node gcc clang bend \
    iverilog vvp verilator souffle swipl scryer-prolog tpl csc csi make python3)"
export PATH
# Use the library paths from the same pinned extraction packages as the compilers.
source "$STATE/extraction-env/env.sh"

mkdir -p "$ROOT/runs"
# Keep the resolved tool identities beside the reports that used them.
cp "$STATE/manifest.json" "$ROOT/runs/boundary-manifest.json"
exec python3 "$ROOT/nix/run-boundary-tests.py" "$@"

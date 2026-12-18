#!/usr/bin/env bash
set -euo pipefail

mode=$1
channel=$2
receipt=$3
mkdir "$receipt"

# Compare the bytes with the commit, not with a snapshot of the worktree.
lock_identity() {
    cmp Cargo.lock <(git show HEAD:Cargo.lock) || return 1
    python3 -c 'import hashlib; print(hashlib.sha256(open("Cargo.lock", "rb").read()).hexdigest())'
}
lock_identity > "$receipt/Cargo.lock.sha256"
trap 'status=$?; trap - EXIT; lock_identity > "$receipt/Cargo.lock.after.sha256" && cmp "$receipt/Cargo.lock."{sha256,after.sha256} || exit 1; exit "$status"' EXIT

git rev-parse HEAD > "$receipt/revision.txt"
rustup toolchain install "$channel" --profile minimal
rustc +"$channel" -Vv | tee "$receipt/rustc.txt"
cargo +"$channel" -V > "$receipt/cargo.txt"
if [[ $mode == test ]]; then
    python3 - <<'PY'
import tomllib
with open('Cargo.toml', 'rb') as f:
    assert tomllib.load(f)['package']['rust-version'] == '1.99'
with open('rust-toolchain.toml', 'rb') as f:
    assert tomllib.load(f)['toolchain']['channel'] == '1.99.0'
PY
    cargo +"$channel" build --locked
    cargo +"$channel" test --locked
elif [[ $mode == release ]]; then
    cargo +"$channel" build --release --locked --target "$4" --bin compiler-lab
else
    exit 2
fi
cargo +"$channel" metadata --locked --no-deps --format-version 1 |
    python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "compiler-lab"))' \
    > "$receipt/version.txt"

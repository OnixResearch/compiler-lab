#!/usr/bin/env bash
set -euo pipefail

if [[ ${FUZZING_ENGINE:-} != libfuzzer || ${SANITIZER:-} != address || ${ARCHITECTURE:-} != x86_64 ]]; then
    echo 'This recipe supports x86_64 libFuzzer with AddressSanitizer only.' >&2
    exit 1
fi

cd "$SRC/compiler-lab"
export RUSTUP_TOOLCHAIN=nightly-2026-11-14
export CARGO_TARGET_DIR="$WORK/case-semantics-target"
cargo fuzz build --release --sanitizer address --target x86_64-unknown-linux-gnu \
    --features fuzzing case_semantics
install -m 644 fuzz/oss-fuzz/case_semantics.options "$OUT/case_semantics.options"
install -m 755 "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/case_semantics" "$OUT/case_semantics"

corpus="$PWD/fuzz/corpus/case_semantics"
mapfile -t seeds < <(awk '!/^#/ && NF { print $1 }' fuzz/oss-fuzz/corpus.tsv)
(
    cd "$corpus"
    zip -j "$OUT/case_semantics_seed_corpus.zip" "${seeds[@]}"
)
install -d "$OUT/licenses"
install -m 644 LICENSE-MIT LICENSE-APACHE fuzz/oss-fuzz/corpus.tsv "$OUT/licenses/"

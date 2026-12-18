#!/bin/sh
set -eu

root="${1:-.tools/wabt}"
revision="98e3a78739833015c703a749725aade0dc053211"

if [ ! -d "$root/.git" ]; then
  git clone https://github.com/WebAssembly/wabt "$root"
fi
git -C "$root" fetch origin "$revision"
git -C "$root" checkout --detach "$revision"
test "$(git -C "$root" rev-parse HEAD)" = "$revision"
git -C "$root" submodule update --init --recursive
root_path="$(cd "$root" && pwd)"

nix shell nixpkgs#cmake nixpkgs#ninja -c sh -c "
  set -eu
  cd '$root_path'
  rm -rf build
  CC=/usr/bin/clang CXX=/usr/bin/clang++ cmake -S . -B build -G Ninja \
    -DCMAKE_C_COMPILER=/usr/bin/clang -DCMAKE_CXX_COMPILER=/usr/bin/clang++ \
    -DBUILD_TESTS=OFF -DBUILD_LIBWASM=OFF -DCMAKE_BUILD_TYPE=Release
  cmake --build build --target wasm2c
"
test -x "$root/build/wasm2c"
printf 'wasm2c=%s\n' "$root/build/wasm2c"
printf 'runtime=%s\n' "$root/wasm2c/wasm-rt-impl.c"
printf 'header=%s\n' "$root/wasm2c/wasm-rt.h"
shasum -a 256 "$root/build/wasm2c" | awk '{print "wasm2c_sha256=" $1}'
shasum -a 256 "$root/wasm2c/wasm-rt-impl.c" | awk '{print "runtime_sha256=" $1}'

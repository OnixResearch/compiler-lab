#!/bin/sh
set -eu

root="${1:-.tools/lean-minimizer}"
toolchain="${LEAN_MINIMIZER_TOOLCHAIN:-.tools/lean4331/lean-4.33.1-darwin_aarch64}"
revision="93bad50053c63d92f2faca8bec7b6aaf73236f33"

if [ ! -d "$root/.git" ]; then
  git clone https://github.com/kim-em/lean-minimizer "$root"
fi
git -C "$root" fetch --depth 1 origin "$revision"
git -C "$root" checkout --detach "$revision"
test "$(git -C "$root" rev-parse HEAD)" = "$revision"

toolchain_path="$(cd "$toolchain" && pwd)"
test -x "$toolchain_path/bin/lake"
(
  cd "$root"
  PATH="$toolchain_path/bin:$PATH" lake build minimize
)
test -x "$root/.lake/build/bin/minimize"
printf 'minimizer=%s\n' "$root/.lake/build/bin/minimize"
printf 'toolchain=%s\n' "$toolchain"
shasum -a 256 "$root/.lake/build/bin/minimize" | awk '{print "sha256=" $1}'

#!/bin/sh
set -eu

root="${1:-.tools/lean-repl}"
tag="v4.33.0"
revision="bbeedf38e0898869fc3b7c009e1ea877b46204e4"
toolchain="leanprover/lean4:v4.33.0"
toolchain_dir="$root/elan/toolchains/leanprover--lean4---v4.33.0"

mkdir -p "$root/bin" "$root/elan"
if [ ! -d "$root/source" ]; then
  git clone --branch "$tag" https://github.com/leanprover-community/repl "$root/source"
fi
git -C "$root/source" checkout --detach "$revision"
test "$(git -C "$root/source" rev-parse HEAD)" = "$revision"

if [ ! -x "$toolchain_dir/bin/lean" ]; then
  ELAN_HOME="$root/elan" .tools/lean-libraries/elan/bin/elan toolchain install "$toolchain"
fi

export ELAN_HOME="$root/elan"
export PATH="$toolchain_dir/bin:$PATH"
cd "$root/source"
ELAN_TOOLCHAIN="$toolchain" lake build
cp "$root/source/.lake/build/bin/repl" "$root/bin/repl"
shasum -a 256 "$root/bin/repl"

#!/bin/sh
set -eu

root="${1:-.tools/semanteq-433}"
source_root="$root/source"
revision="f92767000e14d11744580946980cf874324f5d19"
toolchain="leanprover/lean4:v4.33.0"
elan_home=".tools/lean-repl/elan"
patch="validation/semanteq_433/port.patch"

if [ ! -d "$source_root" ]; then
  git clone https://github.com/leanprover-community/SemantEq "$source_root"
fi
git -C "$source_root" checkout --detach "$revision"
test "$(git -C "$source_root" rev-parse HEAD)" = "$revision"
git -C "$source_root" apply "$PWD/$patch"
printf '%s\n' "$toolchain" > "$source_root/lean-toolchain"
sed -i '' 's/rev = "v4.30.0-rc1"/rev = "v4.33.0"/' "$source_root/lakefile.toml"

export ELAN_HOME="$PWD/$elan_home"
export PATH="$ELAN_HOME/toolchains/leanprover--lean4---v4.33.0/bin:$PATH"
cd "$source_root"
ELAN_TOOLCHAIN="$toolchain" lake update mathlib
ELAN_TOOLCHAIN="$toolchain" lake build SemantEq
ELAN_TOOLCHAIN="$toolchain" lake build semanteq

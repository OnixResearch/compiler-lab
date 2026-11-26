#!/bin/sh
set -eu

root="${1:-.tools/tree-sitter-systemverilog}"
revision="ad3921ba232ba50cf95935bf07554b63b39a1e39"

if [ ! -d "$root" ]; then
  git clone https://github.com/gmlarumbe/tree-sitter-systemverilog "$root"
fi

git -C "$root" checkout --detach "$revision"
test "$(git -C "$root" rev-parse HEAD)" = "$revision"
echo "$root at $revision"

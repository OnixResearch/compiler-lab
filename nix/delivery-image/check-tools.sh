#!/bin/sh
set -eu

cc=/usr/local/bin/gcc
cpp=/usr/local/bin/g++
node=/usr/local/bin/node
[ "$($cc -dumpfullversion)" = "$1" ]
[ "$($cpp -dumpfullversion)" = "$1" ]
[ "$($node --version)" = "v$2" ]

check() {
    [ -x "$1" ]
    printf '\n%s\n' "$1"
    linked=$(ldd "$1")
    printf '%s\n' "$linked"
    case "$linked" in
        *'not found'*|*'/nix/store/'*) exit 1 ;;
    esac
}

check /usr/local/bin/compiler-lab
check "$node"
check "$cc"
check "$cpp"
for part in cc1 cc1plus collect2 as ld; do
    path=$($cpp -print-prog-name="$part")
    case "$path" in
        /*) ;;
        *) path=$(command -v "$path") ;;
    esac
    check "$path"
done

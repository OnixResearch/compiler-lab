#!/usr/bin/env bash
set -euo pipefail

installer=$1
expected=$2
shift 2
if [[ ! "$expected" =~ ^[0-9a-f]{64}$ ]]; then
  echo 'Missing or invalid Nix installer SHA-256' >&2
  exit 1
fi
actual=$(shasum -a 256 < "$installer")
if [[ "${actual%% *}" != "$expected" ]]; then
  echo 'Nix installer SHA-256 mismatch' >&2
  exit 1
fi
exec /bin/sh "$installer" "$@"

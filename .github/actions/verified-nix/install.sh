#!/usr/bin/env bash
set -euo pipefail
unset GH_TOKEN GITHUB_TOKEN INPUT_GITHUB_ACCESS_TOKEN

# See .github/ci/upstream.json for the signed cache objects and Hydra build IDs.
case "${1:-}" in
  standard)
    version=2.35.6
    sha256=6f7bf206efb54cd4941fb274930dbc74fdfc16fcb06757ef261c8d7d69cfd60e
    ;;
  build-system)
    version=2.34.7
    sha256=e9d447ce3d2ff62d7ff9cb6ef401de6fa8acb148839dd00f7271945d7b638b14
    ;;
  *) echo 'Unknown Nix bootstrap profile' >&2; exit 1 ;;
esac

if [[ "$1" == standard ]] && command -v nix >/dev/null; then
  echo 'Use the Nix installation from the runner image'
  exit 0
fi

install_nix() (
  local ssl profiles
  work=$(mktemp -d "$RUNNER_TEMP/nix-bootstrap.XXXXXXXX")
  trap 'rm -rf -- "$work"' EXIT
  case "$RUNNER_OS" in
    Linux) ssl=/etc/ssl/certs/ca-certificates.crt ;;
    macOS) ssl=/etc/ssl/cert.pem ;;
    *) echo 'Unsupported Nix runner' >&2; exit 1 ;;
  esac
  curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 4 --output "$work/install" "https://releases.nixos.org/nix/nix-$version/install"
  printf '%s\n' 'experimental-features = nix-command flakes' "trusted-users = root $USER" > "$work/nix.conf"
  local -a options=(--daemon --yes --no-channel-add --nix-extra-conf-file "$work/nix.conf")
  if [[ "$1" == build-system ]]; then
    printf '%s\n' 'sandbox = true' 'always-allow-substitutes = false' >> "$work/nix.conf"
  else
    printf '%s\n' 'show-trace = true' 'max-jobs = auto' 'always-allow-substitutes = true' >> "$work/nix.conf"
    if [[ "$RUNNER_OS" == macOS ]]; then
      printf 'ssl-cert-file = %s\n' "$ssl" >> "$work/nix.conf"
    elif [[ -c /dev/kvm ]]; then
      if ! { echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' \
        | sudo tee /etc/udev/rules.d/99-verified-nix-kvm.rules &&
        sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=kvm; }; then
        echo 'KVM configuration is not available'
      fi
    fi
    options+=(--daemon-user-count "$(python3 -c 'import os; print((os.cpu_count() or 1) * 2)')")
  fi
  bash "${BASH_SOURCE[0]%/*}/verify-and-run.sh" "$work/install" "$sha256" "${options[@]}"
  profiles=/nix/var/nix/profiles/default
  printf '%s\n' "$profiles/bin" >> "$GITHUB_PATH"
  if [[ "$1" == standard ]]; then
    local nix_link=${NIX_STATE_HOME:+$NIX_STATE_HOME/profile}
    nix_link=${nix_link:-$HOME/.nix-profile}
    printf '%s\n' "$nix_link/bin" >> "$GITHUB_PATH"
    profiles="$profiles $nix_link"
  fi
  printf '%s\n' "NIX_PROFILES=$profiles" "NIX_SSL_CERT_FILE=$ssl" >> "$GITHUB_ENV"
  if [[ -z "${TMPDIR:-}" ]]; then
    printf 'TMPDIR=%s\n' "$RUNNER_TEMP" >> "$GITHUB_ENV"
  fi
)

if [[ "$1" == build-system ]]; then
  mkdir -p runs/build-system-setup
  install_nix "$1" 2>&1 | tee runs/build-system-setup/nix-bootstrap.log
else
  install_nix "$1"
fi

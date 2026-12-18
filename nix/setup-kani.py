#!/usr/bin/env python3
"""Install the pinned Kani release into project-owned state.

Run: python3 nix/setup-kani.py
The command needs Python 3.8+, curl, tar, and rustup on PATH.
Only this explicit setup command downloads tools.

Bundle hashes and the Kani commit come from the upstream release API:
https://api.github.com/repos/model-checking/kani/releases/tags/kani-0.68.0
https://api.github.com/repos/model-checking/kani/git/ref/tags/kani-0.68.0
The Rust commit comes from the pinned Rust distribution manifest:
https://static.rust-lang.org/dist/2026-08-21/channel-rust-nightly.toml
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import urlparse


ROOT = Path(__file__).resolve().parent.parent
PINS = ROOT / "src/validation/kani/pins.json"
STATE = ROOT / ".tools/kani"


def command(args, environment, capture=False):
    return subprocess.run(
        [str(arg) for arg in args],
        env=environment,
        check=True,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
    )


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def host_target():
    machines = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}
    systems = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}
    try:
        return machines[platform.machine()] + "-" + systems[platform.system()]
    except KeyError:
        raise RuntimeError("The pinned Kani release does not support this host")


def install_bundle(archive, install, environment):
    # Reject archive paths outside the one authenticated release directory.
    with tarfile.open(archive) as bundle:
        for member in bundle:
            path = Path(member.name)
            if path.is_absolute() or ".." in path.parts or path.parts[0] != install.name:
                raise RuntimeError("The Kani archive contains an invalid path")
            if not (member.isfile() or member.isdir() or member.issym() or member.islnk()):
                raise RuntimeError("The Kani archive contains an invalid file type")
            if member.issym() or member.islnk():
                link = Path(member.linkname)
                if link.is_absolute() or ".." in link.parts:
                    raise RuntimeError("The Kani archive contains an invalid link")
    with tempfile.TemporaryDirectory(prefix="bundle-", dir=STATE) as temporary:
        command(["tar", "-xzf", archive, "-C", temporary], environment)
        extracted = Path(temporary) / install.name
        previous = Path(temporary) / "previous"
        if install.exists():
            install.rename(previous)
        try:
            extracted.rename(install)
        except OSError:
            if previous.exists():
                previous.rename(install)
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustup", help="Path to an installed rustup executable")
    options = parser.parse_args()
    pins = json.loads(PINS.read_text())
    if pins["schema"] != 1:
        raise RuntimeError("Unsupported Kani pin schema")
    target = host_target()
    bundle = pins["bundles"][target]
    rustup = options.rustup or shutil.which("rustup")
    if not rustup:
        raise RuntimeError("Install rustup or select it with --rustup")
    rustup = str(Path(rustup).resolve())
    STATE.mkdir(parents=True, exist_ok=True)
    environment = os.environ.copy()
    environment.update({
        "CARGO_HOME": str(STATE / "cargo"),
        "RUSTUP_HOME": str(STATE / "rustup"),
        "RUSTUP_AUTO_INSTALL": "0",
        "RUSTUP_TOOLCHAIN": pins["rust_toolchain"] + "-" + target,
        "RUSTUP_DIST_SERVER": "https://static.rust-lang.org",
        "RUSTUP_UPDATE_ROOT": "https://static.rust-lang.org/rustup",
    })
    for variable in ["RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]:
        environment.pop(variable, None)
    downloads = STATE / "downloads"
    downloads.mkdir(exist_ok=True)
    archive = downloads / Path(urlparse(bundle["url"]).path).name
    if not archive.exists():
        partial = archive.with_suffix(archive.suffix + ".partial")
        command(["curl", "--fail", "--location", "--retry", "3", "--output", partial, bundle["url"]], environment)
        if sha256(partial) != bundle["sha256"]:
            raise RuntimeError("Kani bundle SHA-256 mismatch. The partial download remains as evidence")
        partial.replace(archive)
    if sha256(archive) != bundle["sha256"]:
        raise RuntimeError("Kani bundle SHA-256 mismatch. Refuse the cached archive")
    install = STATE / ("kani-" + pins["kani_version"])
    install_bundle(archive, install, environment)
    toolchain_name = pins["rust_toolchain"] + "-" + target
    if (install / "rust-toolchain-version").read_text().strip() != toolchain_name:
        raise RuntimeError("Kani bundle Rust toolchain mismatch")
    command([
        rustup, "toolchain", "install", toolchain_name, "--profile", "minimal",
        "--component", "rustc-dev,rust-src,llvm-tools,rustfmt", "--no-self-update",
    ], environment)
    toolchain = STATE / "rustup/toolchains" / toolchain_name
    link = install / "toolchain"
    if link.is_symlink():
        link.unlink()
    elif link.exists():
        raise RuntimeError("The Kani toolchain path is not a setup-owned symlink")
    link.symlink_to(os.path.relpath(toolchain, install))
    environment["PATH"] = str(install / "bin") + os.pathsep + environment.get("PATH", "")
    rustc = command([toolchain / "bin/rustc", "--version", "--verbose"], environment, True).stdout
    compiler = command([install / "bin/kani-compiler", "--version", "--verbose"], environment, True).stdout
    for identity in [rustc, compiler]:
        if "commit-hash: " + pins["rustc_commit"] + "\n" not in identity:
            raise RuntimeError("Pinned Rust compiler commit mismatch")
        if "host: " + target + "\n" not in identity:
            raise RuntimeError("Pinned Rust compiler host mismatch")
    rustc_short = command([toolchain / "bin/rustc", "--version"], environment, True).stdout.strip()
    if rustc_short != (install / "rustc-version").read_text().strip():
        raise RuntimeError("Kani bundle and installed Rust identities differ")
    kani = command([install / "bin/kani-driver", "--version", "--verbose"], environment, True).stdout
    expected = "Kani Rust Verifier " + pins["kani_version"] + " (kani-" + pins["kani_version"] + ") (standalone)"
    if kani.splitlines()[0] != expected or "(commit " + pins["rustc_commit"][:8] + " " not in kani:
        raise RuntimeError("Pinned Kani identity mismatch")
    cbmc = command([install / "bin/cbmc", "--version"], environment, True).stdout
    if cbmc.split()[0] != pins["cbmc_version"]:
        raise RuntimeError("Pinned CBMC version mismatch")
    identity = {
        "schema": 1,
        "expected": pins,
        "host": target,
        "bundle_sha256": bundle["sha256"],
        "executable": str(install / "bin/kani-driver"),
        "backend": str(install / "bin/cbmc"),
        "toolchain": str(toolchain),
        "kani_verbose": kani,
        "rustc_verbose": rustc,
        "kani_compiler_verbose": compiler,
        "cbmc_version": cbmc,
    }
    (STATE / "identity.json").write_text(json.dumps(identity, indent=2) + "\n")
    print(kani, end="")
    print("Kani executable: " + identity["executable"])
    print("Identity record: " + str(STATE / "identity.json"))


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, subprocess.CalledProcessError) as error:
        print("Kani setup failed: " + str(error), file=sys.stderr)
        sys.exit(1)

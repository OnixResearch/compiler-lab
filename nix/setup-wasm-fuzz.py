#!/usr/bin/env python3
"""Install the pinned Wasm fuzz tools under one root.

Run: python3 nix/setup-wasm-fuzz.py
This command uses only local execution and public downloads.
The command does not change global toolchains or remove caches.
The digest pins cover the aarch64-macos release binaries.
The /tmp development installs differ from the release binaries.
"""

import argparse
import hashlib
import json
import platform
import tarfile
import tempfile
import urllib.request
from pathlib import Path

WASM_TOOLS = "1.263.0"
WASMTIME = "51.0.0"
WASMI = "2.0.2"

PINS = {
    "wasm-tools": "b89204b6c3b3e909b2d40003347307c98a6c23c3ff828a6ee669d872f903f3cb",
    "wasmtime": "e14e404d8238ae24edad2955ea3cf978537fa34427ec764762414975a9872917",
    "wasmi": "f0b38aee5889234a4258171cee3d9daa454d379e3a86c14e9b5cda40da4d6190",
}


def targets():
    machine = "aarch64" if platform.machine() in ("arm64", "aarch64") else "x86_64"
    system = {"Darwin": "macos", "Linux": "linux"}.get(platform.system())
    if system is None:
        raise SystemExit(f"unsupported platform {platform.system()}")
    pair = f"{machine}-{system}"
    return [
        (
            "wasm-tools",
            f"https://github.com/bytecodealliance/wasm-tools/releases/download/v{WASM_TOOLS}/wasm-tools-{WASM_TOOLS}-{pair}.tar.gz",
            f"wasm-tools-{WASM_TOOLS}-{pair}/wasm-tools",
        ),
        (
            "wasmtime",
            f"https://github.com/bytecodealliance/wasmtime/releases/download/v{WASMTIME}/wasmtime-v{WASMTIME}-{pair}.tar.xz",
            f"wasmtime-v{WASMTIME}-{pair}/wasmtime",
        ),
        (
            "wasmi",
            f"https://github.com/wasmi-labs/wasmi/releases/download/v{WASMI}/wasmi-v{WASMI}-{pair}-full.tar.xz",
            f"wasmi-v{WASMI}-{pair}-full/wasmi",
        ),
    ]


def install(url, member, digest, root):
    with urllib.request.urlopen(url) as response:
        payload = response.read()
    with tempfile.NamedTemporaryFile() as handle:
        handle.write(payload)
        handle.flush()
        with tarfile.open(handle.name) as archive:
            candidate = archive.extractfile(member)
            if candidate is None:
                raise SystemExit(f"{url} has no member {member}")
            data = candidate.read()
    actual = hashlib.sha256(data).hexdigest()
    if actual != digest:
        raise SystemExit(f"{member} digest {actual} does not match the pin {digest}")
    destination = root / "bin" / member.rsplit("/", 1)[-1]
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(data)
    destination.chmod(0o755)
    print(f"installed {destination} sha256 {actual}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/wasm-fuzz")
    args = parser.parse_args()
    root = Path(args.root)
    for name, url, member in targets():
        install(url, member, PINS[name], root)
    (root / "manifest.json").write_text(
        json.dumps(
            {
                "schema": 1,
                "versions": {
                    "wasm-tools": WASM_TOOLS,
                    "wasmtime": WASMTIME,
                    "wasmi": WASMI,
                },
                "sha256": PINS,
            },
            indent=2,
        )
        + "\n"
    )
    print(f"wrote {root / 'manifest.json'}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Install the pinned x4c compiler.

Run: python3 nix/setup-x4c.py
This command uses only local execution and public downloads.
The command does not change global toolchains or remove caches.
The checkout pins the upstream revision and its rust-toolchain.toml.
"""

import argparse
import hashlib
import subprocess
from pathlib import Path

REV = "89b725ca3d534089675ef59f1606882218b6a3c8"
URL = "https://github.com/oxidecomputer/p4"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/x4c")
    args = parser.parse_args()
    root = Path(args.root)
    checkout = root / "src"
    if not checkout.is_dir():
        checkout.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "clone", "--quiet", URL, str(checkout)], check=True)
    subprocess.run(["git", "-C", str(checkout), "checkout", "--quiet", REV], check=True)
    subprocess.run(
        ["cargo", "install", "--path", "x4c", "--locked", "--root", str(root.resolve())],
        cwd=checkout,
        check=True,
    )
    binary = root / "bin" / "x4c"
    print(f"installed {binary} {REV} sha256 {hashlib.sha256(binary.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()

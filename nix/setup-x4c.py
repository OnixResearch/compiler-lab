#!/usr/bin/env python3
"""Clone and build the pinned x4c toolchain under one root.

Run: python3 nix/setup-x4c.py
This command uses only local execution and public downloads.
It does not change global toolchains or remove caches.
"""

import argparse
import json
import subprocess
from pathlib import Path

PIN = "89b725ca3d534089675ef59f1606882218b6a3c8"
REPOSITORY = "https://github.com/oxidecomputer/p4"


def command(arguments, cwd=None):
    subprocess.run(arguments, check=True, text=True, cwd=cwd)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True, type=Path)
    options = parser.parse_args()
    out = options.out.resolve()
    if out.exists():
        raise SystemExit(f"The output path already exists at {out}")
    source = out / "src"
    out.mkdir(parents=True)
    command(["git", "clone", "--quiet", REPOSITORY, str(source)])
    command(["git", "checkout", "--quiet", PIN], cwd=source)
    head = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=source, capture_output=True, text=True, check=True
    ).stdout.strip()
    if head != PIN:
        raise SystemExit(f"The clone head is {head}")
    command(["cargo", "build", "--release", "--locked", "-p", "x4c"], cwd=source)
    binary = source / "target/release/x4c"
    (out / "bin").mkdir()
    (out / "bin/x4c").symlink_to(binary)
    pins = {
        "schema": 1,
        "repository": REPOSITORY,
        "commit": PIN,
        "binary": str(binary),
    }
    (out / "pins.json").write_text(json.dumps(pins, indent=2) + "\n")
    print(json.dumps({"outcome": "pass", "pins": pins}, indent=2))


if __name__ == "__main__":
    main()

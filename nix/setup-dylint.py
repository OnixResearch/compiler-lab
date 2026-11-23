#!/usr/bin/env python3
"""Install the pinned Dylint tools and toolchain."""

import argparse
import hashlib
import subprocess
from pathlib import Path

TOOLCHAIN = "nightly-2026-08-20"
VERSION = "6.4.0"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/dylint")
    args = parser.parse_args()
    subprocess.run(
        [
            "rustup",
            "toolchain",
            "install",
            TOOLCHAIN,
            "--profile",
            "minimal",
            "--component",
            "rustc-dev",
            "--component",
            "llvm-tools-preview",
        ],
        check=True,
    )
    for crate in ("cargo-dylint", "dylint-link"):
        subprocess.run(
            [
                "cargo",
                "install",
                crate,
                "--version",
                f"={VERSION}",
                "--locked",
                "--root",
                args.root,
            ],
            check=True,
        )
    for name in ("cargo-dylint", "dylint-link"):
        path = Path(args.root) / "bin" / name
        print(f"{path} sha256 {hashlib.sha256(path.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()

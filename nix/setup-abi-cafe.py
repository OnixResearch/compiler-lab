#!/usr/bin/env python3
"""Install the pinned ABI Cafe binary."""

import argparse
import hashlib
import subprocess
from pathlib import Path

VERSION = "1.1.0"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/abi-cafe")
    args = parser.parse_args()
    subprocess.run(
        [
            "cargo",
            "install",
            "abi-cafe",
            "--version",
            f"={VERSION}",
            "--locked",
            "--root",
            args.root,
        ],
        check=True,
    )
    binary = Path(args.root) / "bin" / "abi-cafe"
    print(f"installed {binary} {VERSION} sha256 {hashlib.sha256(binary.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()

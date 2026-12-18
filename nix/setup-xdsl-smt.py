#!/usr/bin/env python3
"""Install the pinned xDSL SMT closure."""

import argparse
import hashlib
import subprocess
import sys
from pathlib import Path

PIN = "dd30235009046929c7e8a17f4b2000e375296566"
REPOSITORY = "https://github.com/opencompl/xdsl-smt"
XDSL = "0.48.3"
Z3 = "4.15.1.0"


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/xdsl-smt")
    parser.add_argument("--source", default=".tools/xdsl-smt-src")
    parser.add_argument("--python", default=sys.executable)
    args = parser.parse_args()
    root = Path(args.root)
    source = Path(args.source)
    if not source.is_dir():
        subprocess.run(["git", "clone", REPOSITORY, str(source)], check=True)
    subprocess.run(
        ["git", "-C", str(source), "fetch", "--depth", "1", "origin", PIN],
        check=True,
    )
    subprocess.run(["git", "-C", str(source), "checkout", PIN], check=True)
    root.mkdir(parents=True, exist_ok=True)
    subprocess.run([args.python, "-m", "venv", str(root)], check=True)
    pip = root / "bin" / "pip"
    subprocess.run(
        [str(pip), "install", "--quiet", f"xdsl=={XDSL}", f"z3-solver=={Z3}"],
        check=True,
    )
    subprocess.run(
        [str(pip), "install", "--quiet", str(source)],
        check=True,
    )
    version = subprocess.run(
        [str(root / "bin" / "z3"), "--version"],
        capture_output=True,
        text=True,
        check=False,
    ).stdout.strip()
    print(f"source {source} {PIN}")
    print(f"z3 {version} sha256 {digest(root / 'bin' / 'z3')}")
    for name in ("xdsl-tv", "verify-pdl"):
        print(f"{name} sha256 {digest(root / 'bin' / name)}")


if __name__ == "__main__":
    main()

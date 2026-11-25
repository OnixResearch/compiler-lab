#!/usr/bin/env python3
"""Clone the pinned iddqd harness and record the Soteria toolchain paths.

Run: python3 nix/setup-soteria.py
This command uses only local execution and public downloads.
The Soteria install itself comes from `cargo soteria setup`.
"""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

PIN = "a794b0a57d18ca3ef5cc261cfbcb6b970301acb4"
REPOSITORY = "https://github.com/oxidecomputer/iddqd"
CLANG = "/nix/store/qsl14qgcaf1y526f6an28kp1s8pal3h1-clang-21.1.8/bin/clang"
LLVM_LIB = "/nix/store/a4diviv95h6165dydslhz01mi5wyg4am-llvm-21.1.8-lib/lib"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True, type=Path)
    options = parser.parse_args()
    out = options.out.resolve()
    if out.exists():
        raise SystemExit(f"The output path already exists at {out}")
    out.mkdir(parents=True)
    source = out / "iddqd"
    subprocess.run(["git", "clone", "--quiet", REPOSITORY, str(source)], check=True)
    subprocess.run(["git", "checkout", "--quiet", PIN], cwd=source, check=True)
    head = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=source, capture_output=True, text=True, check=True
    ).stdout.strip()
    if head != PIN:
        raise SystemExit(f"The clone head is {head}")
    home = Path.home() / ".soteria"
    soteria = sorted(home.glob("*/bin/soteria-rust"), reverse=True)
    pins = {
        "schema": 1,
        "repository": REPOSITORY,
        "commit": PIN,
        "clang": CLANG,
        "llvm_lib": LLVM_LIB,
        "clang_present": Path(CLANG).is_file(),
        "llvm_lib_present": Path(LLVM_LIB).is_dir(),
        "soteria_home": str(home),
        "soteria_binary": str(soteria[0]) if soteria else None,
    }
    (out / "pins.json").write_text(json.dumps(pins, indent=2) + "\n")
    print(json.dumps(pins, indent=2))


if __name__ == "__main__":
    main()

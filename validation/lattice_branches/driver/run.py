#!/usr/bin/env python3
"""Build the Lattice branch driver and run both fixture branches.

The driver needs a checkout of Lattice at the pinned revision. The checkout
must contain its vendor-cargo-deps tree and Cargo.lock. This script copies the
driver crate to a temporary build directory, writes the checkout path into the
copied manifest, builds with the checkout's pinned toolchain channel, and then
normalizes the capture.

Use ``python3 validation/lattice_branches/driver/run.py --lattice-src PATH``.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
NORMALIZE = ROOT / "validation" / "lattice_branches" / "normalize.py"


def toolchain(lattice):
    text = (lattice / "rust-toolchain.toml").read_text()
    match = re.search(r'^channel\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if match is None:
        raise SystemExit("the Lattice checkout has no toolchain channel")
    return match.group(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lattice-src", type=Path, required=True)
    parser.add_argument("--capture", type=Path, default=HERE.parent / "capture")
    parser.add_argument("--target-dir", type=Path)
    parser.add_argument("--build-dir", type=Path)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    lattice = args.lattice_src.resolve()
    if not (lattice / "vendor-cargo-deps").is_dir():
        raise SystemExit(f"{lattice} has no vendor-cargo-deps tree")

    temporary = None
    if args.build_dir is None:
        temporary = tempfile.TemporaryDirectory(prefix="lattice-driver-")
        build = Path(temporary.name)
    else:
        build = args.build_dir
        build.mkdir(parents=True, exist_ok=True)
    shutil.copytree(HERE / "src", build / "src", dirs_exist_ok=True)
    manifest = (HERE / "Cargo.toml").read_text().replace("__LATTICE_SRC__", str(lattice))
    (build / "Cargo.toml").write_text(manifest)
    shutil.copy2(lattice / "Cargo.lock", build / "Cargo.lock")

    target = (args.target_dir or (build / "target")).resolve()
    environment = dict(os.environ)
    environment["RUSTUP_TOOLCHAIN"] = toolchain(lattice)
    environment["CARGO_TARGET_DIR"] = str(target)
    command = ["cargo", "build"]
    if args.offline:
        command.append("--offline")
    subprocess.run(command, cwd=build, env=environment, check=True)

    binary = target / "debug" / "lattice-branch-driver"
    args.capture.mkdir(parents=True, exist_ok=True)
    subprocess.run([str(binary), "--out", str(args.capture)], check=True)
    subprocess.run([sys.executable, str(NORMALIZE), str(args.capture),
                    "--driver", str(binary)], check=True)
    if temporary is not None:
        temporary.cleanup()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

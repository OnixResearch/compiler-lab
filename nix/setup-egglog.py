#!/usr/bin/env python3
"""Install the pinned egglog binary.

Run: python3 nix/setup-egglog.py
This command uses only local execution and public downloads.
The command does not change global toolchains or remove caches.
The checkout pins the upstream revision. The build drops the mimalloc
allocator override, because that crate fails to link on this host.
"""

import argparse
import hashlib
import subprocess
from pathlib import Path

REV = "d89bc58adc9b9a87a8f571c5b9ad75d686d226e6"
URL = "https://github.com/egraphs-good/egglog"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=".tools/egglog")
    args = parser.parse_args()
    root = Path(args.root)
    checkout = root / "src"
    if not checkout.is_dir():
        checkout.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "clone", "--quiet", URL, str(checkout)], check=True)
    subprocess.run(["git", "-C", str(checkout), "checkout", "--quiet", REV], check=True)
    manifest = checkout / "Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            '''bin = [
  "serde",
  "graphviz",
  "dep:clap",
  "dep:env_logger",
  "dep:chrono",
  "dep:mimalloc",
]''',
            '''bin = [
  "serde",
  "graphviz",
  "dep:clap",
  "dep:env_logger",
  "dep:chrono",
]''',
        )
    )
    main_rs = checkout / "src" / "main.rs"
    main_rs.write_text(
        main_rs.read_text().replace(
'''#[cfg(feature = "bin")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
''',
            "",
        )
    )
    subprocess.run(
        [
            "cargo",
            "install",
            "--path",
            ".",
            "--locked",
            "--no-default-features",
            "--features",
            "bin",
            "--root",
            str(root.resolve()),
        ],
        cwd=checkout,
        check=True,
    )
    binary = root / "bin" / "egglog"
    print(f"installed {binary} {REV} sha256 {hashlib.sha256(binary.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()

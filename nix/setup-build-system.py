#!/usr/bin/env python3
"""Get pinned build tools in an explicit setup phase."""

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ADAPTERS = ["mantle", "crane", "crate2nix", "naersk", "nixpkgs", "buck2", "bazel", "bazel-rules-rs"]


def load_fragment(name):
    path = Path(__file__).with_name(name)
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def merge(record, fragment):
    for key in ["sources", "tools", "identities"]:
        for name, value in fragment.get(key, {}).items():
            if name in record[key] and record[key][name] != str(value):
                raise RuntimeError(f"Setup identity conflict: {key}.{name}")
            record[key][name] = str(value)
    for key in ["toolchain", "cargo_home", "target"]:
        if key in fragment:
            record[key] = str(fragment[key])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adapter", action="append", choices=ADAPTERS, required=True)
    parser.add_argument("--root", type=Path, default=Path(".tools/build-system"))
    parser.add_argument("--toolchain", default="1.99.0")
    parser.add_argument("--target")
    parser.add_argument("--min-free-gib", type=int, default=0, help="Optional caller-selected free-space guard")
    parser.add_argument("--mantle-source", type=Path)
    parser.add_argument("--artifact-source", type=Path)
    parser.add_argument("--tigerstyle-source", type=Path)
    parser.add_argument("--octet-source", type=Path)
    parser.add_argument("--cairn-source", type=Path)
    parser.add_argument("--valence-source", type=Path)
    parser.add_argument("--basalt-source", type=Path)
    args = parser.parse_args()
    args.adapters = list(dict.fromkeys(args.adapter))
    root = args.root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    free = shutil.disk_usage(root).free
    if args.min_free_gib < 0:
        raise RuntimeError("The free-space guard must not be negative")
    print(f"Selected adapters: {', '.join(args.adapters)}. Free space: {free / 1024**3:.2f} GiB.", flush=True)
    if free < args.min_free_gib * 1024**3:
        raise RuntimeError(
            f"The caller-selected free-space guard needs {args.min_free_gib} GiB. "
            f"Available: {free / 1024**3:.2f} GiB."
        )
    if args.toolchain != "1.99.0":
        raise RuntimeError("The setup supports only the pinned compiler 1.99.0")
    if not shutil.which("nix"):
        raise RuntimeError("Nix is necessary for the common pinned compiler and native tools")
    record = {
        "schema": 1,
        "root": str(root),
        "sources": {},
        "tools": {},
        "identities": {},
        "cargo_home": str(root / "cargo-home"),
        "target": args.target or "",
    }
    merge(record, load_fragment("build-system-nix.py").setup(args, root))
    compiler = Path(record["toolchain"])
    args.compiler_root = compiler
    args.declared_tools = dict(record["tools"])
    rustc = compiler / "bin/rustc"
    version = subprocess.run([str(rustc), "-vV"], check=True, text=True, capture_output=True).stdout
    target = next((line.removeprefix("host: ") for line in version.splitlines() if line.startswith("host: ")), None)
    if not target or (args.target and args.target != target):
        raise RuntimeError("This campaign needs the native compiler host target")
    args.target = target
    record["target"] = target
    record["identities"]["compiler-under-test-version"] = version
    record["identities"]["compiler-under-test-sha256"] = hashlib.sha256(rustc.read_bytes()).hexdigest()
    for name in ["mantle", "buck-bazel"]:
        selected = name == "mantle" and "mantle" in args.adapters
        selected = selected or name == "buck-bazel" and any(adapter in args.adapters for adapter in ["buck2", "bazel", "bazel-rules-rs"])
        if selected:
            merge(record, load_fragment(f"build-system-{name}.py").setup(args, root))
    rustup = shutil.which("rustup")
    if not rustup:
        raise RuntimeError("rustup is necessary for the existing compiler-lab self-probe")
    cargo_home = Path(record["cargo_home"])
    cargo_home.mkdir(parents=True, exist_ok=True)
    rustup_home = root / "rustup-home"
    rustup_home.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ, RUSTUP_HOME=str(rustup_home), CARGO_HOME=str(cargo_home))
    subprocess.run([rustup, "toolchain", "link", "compiler-lab-build", str(compiler)], env=environment, check=True)
    record["tools"]["rustup"] = str(Path(rustup).resolve())
    record["identities"]["rustup-version"] = subprocess.run([rustup, "--version"], text=True, capture_output=True, check=True).stdout
    if any(adapter in args.adapters for adapter in ["buck2", "bazel", "bazel-rules-rs"]):
        paths = [str(compiler / "bin")]
        for name in [
            "buck-bazel-runtime-env", "buck-bazel-shell", "buck-bazel-cc",
            "buck-bazel-python", "rustup", "buck-bazel-c-compiler", "buck-bazel-cxx",
            "buck-bazel-linker", "buck-bazel-archiver", "buck-bazel-cxx-utilities",
            "buck-bazel-llvm-link", "buck-bazel-lld", "buck-bazel-cc-linker",
        ]:
            if name in record["tools"]:
                directory = str(Path(record["tools"][name]).parent)
                if directory not in paths:
                    paths.append(directory)
        record["identities"]["buck-bazel-path"] = os.pathsep.join(paths)
    record["identities"]["bootstrap-boundary"] = "Tool setup uses upstream bootstrap compilers. Validation uses only the declared compiler root."
    destination = root / "setup.json"
    destination.write_text(json.dumps(record, indent=2) + "\n")
    print(destination)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Build-system setup failed: {error}", file=sys.stderr)
        sys.exit(1)

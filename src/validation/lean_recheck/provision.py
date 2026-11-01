#!/usr/bin/env python3
"""Acquire pinned public sources and build local Lean checker profiles."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

EXPORTS = {
    "leanprover/lean4:v4.29.0": "caccfbebbc99077962b3321125b2375bb3fa22db",
    "leanprover/lean4:v4.30.0-rc1": "fb517af7d71065b28c256348afdf764308acc369",
    "leanprover/lean4:v4.33.0": "15f6055e299ad5b89345e533cc2192f4cc00f659",
    "leanprover/lean4:v4.34.0": "076e8e57707e813375e8f9da8bf989799ace9680",
    "leanprover/lean4:v4.35.0": "5a9a355dc6c5fd82b69058d433e2ae2e8dfbf8fe",
}
NANODA = "8de7e0c4ed3052745a7f8725164efd9e76d84c56"


def run(*args, cwd=None, env=None):
    subprocess.run([str(value) for value in args], cwd=cwd, env=env, check=True)


def acquire(url, path, revision):
    if not (path / ".git").exists():
        run("git", "clone", "--no-checkout", url, path)
    run("git", "-C", path, "checkout", "--detach", revision)


def identity(path, revision):
    path = path.resolve(strict=True)
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(65536), b""):
            digest.update(block)
    return {"path": str(path), "sha256": digest.hexdigest(), "source_revision": revision}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lean430", type=Path, required=True, help="Lean 4.30.0-rc1 toolchain directory")
    parser.add_argument("--lean433", type=Path, required=True, help="Lean 4.33.0 toolchain directory")
    parser.add_argument("--lean429", type=Path, help="Optional Lean 4.29.0 toolchain directory")
    parser.add_argument("--lean434", type=Path, help="Optional Lean 4.34.0 toolchain directory")
    parser.add_argument("--lean435", type=Path, help="Optional Lean 4.35.0 toolchain directory")
    parser.add_argument("--root", type=Path, default=Path(".tools/lean-recheck"))
    args = parser.parse_args()
    root = args.root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    nanoda = root / "nanoda"
    acquire("https://github.com/ammkrn/nanoda_lib.git", nanoda, NANODA)
    run("cargo", "build", "--release", "--locked", "--manifest-path", nanoda / "Cargo.toml", cwd=nanoda)
    target = Path(os.environ.get("CARGO_TARGET_DIR", nanoda / "target"))
    if not target.is_absolute():
        target = nanoda / target
    binary = root / "bin/nanoda_bin"
    binary.parent.mkdir(exist_ok=True)
    shutil.copy2(target / "release/nanoda_bin", binary)
    independent = identity(binary, NANODA)
    profiles = {}
    for (toolchain, revision), lean_root in zip(
        EXPORTS.items(), [args.lean429, args.lean430, args.lean433, args.lean434, args.lean435]
    ):
        if lean_root is None:
            continue
        lean_root = lean_root.resolve(strict=True)
        lean = lean_root / "bin/lean"
        version = subprocess.check_output([str(lean), "--version"], text=True).strip()
        expected = toolchain.split(":v", 1)[1]
        if f"version {expected}," not in version:
            raise SystemExit(f"Wrong Lean toolchain: {version}")
        source = root / ("export-" + expected)
        acquire("https://github.com/leanprover/lean4export.git", source, revision)
        env = dict(os.environ, PATH=str(lean_root / "bin") + os.pathsep + os.environ.get("PATH", ""))
        env.pop("LEAN_PATH", None)
        env.pop("LEAN_TOOLCHAIN", None)
        env["LEAN_SYSROOT"] = str(lean_root)
        run(lean_root / "bin/lake", "build", cwd=source, env=env)
        profiles[toolchain] = {
            "lean": identity(lean, toolchain),
            "leanchecker": identity(lean_root / "bin/leanchecker", toolchain),
            "exporter": identity(source / ".lake/build/bin/lean4export", revision),
            "nanoda": independent,
            "format": "3.1.0",
        }
    destination = root / "profiles.json"
    destination.write_text(json.dumps({"schema": 1, "profiles": profiles}, indent=2) + "\n")
    print(destination)


if __name__ == "__main__":
    main()

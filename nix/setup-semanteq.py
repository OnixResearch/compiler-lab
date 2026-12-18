#!/usr/bin/env python3
"""Prepare the isolated SemantEq tools. Do not change the global Lean toolchain."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent.parent
REVISION = "f92767000e14d11744580946980cf874324f5d19"
MATHLIB = "0c154d67103f74be3a0f2c509f72ccbf5be9f2a7"
LEAN = "leanprover/lean4:v4.30.0-rc1"


def run(arguments, directory, environment, capture=False):
    return subprocess.run(
        [str(argument) for argument in arguments], cwd=directory,
        env=environment, check=True, text=True,
        stdout=subprocess.PIPE if capture else None,
    )


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()

def prepare_patches(source, patch, environment, apply=True):
    changes = json.loads(patch.read_text())
    if changes["schema"] != 2:
        raise RuntimeError("The auditor patch schema differs")
    by_file = {}
    for change in changes["changes"]:
        by_file.setdefault(change["file"], []).append(change)
    changed = set(run(
        ["git", "diff", "--name-only", REVISION, "--"],
        source, environment, True,
    ).stdout.splitlines())
    if not changed.issubset(by_file):
        raise RuntimeError("The partial source contains an unrelated tracked change")
    untracked = run(
        ["git", "ls-files", "--others", "--exclude-standard"],
        source, environment, True,
    ).stdout.strip()
    if untracked:
        raise RuntimeError("The partial source contains an untracked file: " + untracked)
    for name, edits in by_file.items():
        target = source / name
        if target.is_symlink() or not target.is_file():
            raise RuntimeError("The patch target is not a regular file: " + name)
        pristine = run(
            ["git", "show", REVISION + ":" + name],
            source, environment, True,
        ).stdout
        expected = pristine
        for change in edits:
            if expected.count(change["old"]) != 1:
                raise RuntimeError("The auditor patch does not match pinned source: " + name)
            expected = expected.replace(change["old"], change["new"], 1)
        actual = target.read_text()
        if actual == expected:
            continue
        if actual != pristine:
            raise RuntimeError("The partial source has an unsupported patch state: " + name)
        if not apply:
            raise RuntimeError("The completed setup lacks its recorded auditor patch: " + name)
        target.write_text(expected)


def check_packages(source, manifest, environment):
    for package in manifest["packages"]:
        package_root = source / ".lake/packages" / package["name"]
        if package_root.is_symlink() or not package_root.is_dir():
            raise RuntimeError("The partial setup lacks a pinned dependency: " + package["name"])
        actual = run(["git", "rev-parse", "HEAD"], package_root, environment, True).stdout.strip()
        if actual != package["rev"]:
            raise RuntimeError("The dependency identity differs: " + package["name"])
        run(["git", "diff", "--exit-code", "HEAD", "--"], package_root, environment, True)



def canonical_records(records):
    inventory = {}
    for record in records:
        path = Path(record["path"])
        if not path.is_absolute() or path.resolve(strict=True) != path:
            raise RuntimeError("The old receipt contains a noncanonical artifact path")
        previous = inventory.setdefault(str(path), record["sha256"])
        if previous != record["sha256"]:
            raise RuntimeError("Canonical artifact aliases disagree: " + str(path))
    return inventory


def canonical_inventory(paths):
    canonical = {path.resolve(strict=True) for path in paths if path.is_file()}
    return [{"path": str(path), "sha256": sha256(path)} for path in sorted(canonical)]


def refresh_receipt(state, previous_bytes, receipt):
    previous = json.loads(previous_bytes)
    old_metadata = {key: value for key, value in previous.items() if key != "files"}
    new_metadata = {key: value for key, value in receipt.items() if key != "files"}
    if old_metadata != new_metadata:
        raise RuntimeError("The receipt refresh changed tool metadata")
    if canonical_records(previous["files"]) != canonical_records(receipt["files"]):
        raise RuntimeError("The receipt refresh changed artifact coverage or content")
    path = state / "setup.json"
    replacement = (json.dumps(receipt, indent=2) + "\n").encode()
    if previous_bytes == replacement:
        print("The setup receipt is already canonical")
        return
    backup = state / "setup.before-refresh.json"
    if backup.is_symlink():
        raise RuntimeError("The receipt backup is a symbolic link")
    if backup.exists():
        if backup.read_bytes() != previous_bytes:
            raise RuntimeError("An unrelated receipt backup already exists")
    else:
        with backup.open("xb") as output:
            output.write(previous_bytes)
    with tempfile.TemporaryDirectory(prefix="receipt-refresh-", dir=state) as temporary:
        candidate = Path(temporary) / "setup.json"
        candidate.write_bytes(replacement)
        if path.read_bytes() != previous_bytes:
            raise RuntimeError("The setup receipt changed during refresh")
        os.replace(candidate, path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT / ".tools/semanteq")
    parser.add_argument("--min-free-mib", type=int, default=256)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--resume-cache", action="store_true",
                      help="Resume the failed cache step without source or toolchain acquisition.")
    mode.add_argument("--refresh-receipt", action="store_true",
                      help="Deduplicate an unchanged completed setup receipt without any build.")
    args = parser.parse_args()
    continuing = args.resume_cache or args.refresh_receipt
    state = args.root.absolute()
    if continuing:
        if state.is_symlink() or not state.is_dir():
            raise RuntimeError("Cache continuation needs a regular partial setup root")
        if (state / "elan").is_symlink():
            raise RuntimeError("The partial setup toolchain root is a symbolic link")
        receipt_path = state / "setup.json"
        if args.resume_cache and receipt_path.exists():
            raise RuntimeError("The isolated setup already has a receipt")
        if args.refresh_receipt and (receipt_path.is_symlink() or not receipt_path.is_file()):
            raise RuntimeError("Receipt refresh needs an existing regular setup receipt")
    elif state.exists() or state.is_symlink():
        raise RuntimeError("The setup needs a new isolated root")
    previous_bytes = (state / "setup.json").read_bytes() if args.refresh_receipt else None
    state.parent.mkdir(parents=True, exist_ok=True)
    if args.min_free_mib < 0:
        raise RuntimeError("The free-space reserve cannot be negative")
    if shutil.disk_usage(state.parent).free < args.min_free_mib * 1024**2:
        raise RuntimeError("The free-space reserve exceeds available storage")
    for program in ["git", "elan", "cc"]:
        if shutil.which(program) is None:
            raise RuntimeError("The setup needs " + program)
    if not continuing:
        state.mkdir()
    home = state / "home"
    if continuing:
        if home.is_symlink() or not home.is_dir():
            raise RuntimeError("The partial setup lacks its isolated home")
    else:
        home.mkdir()
    environment = {
        "PATH": os.environ["PATH"], "HOME": str(home),
        "ELAN_HOME": str(state / "elan"), "LEAN_ABORT_ON_PANIC": "1",
    }
    source = state / "source"
    if continuing:
        if source.is_symlink() or not source.is_dir():
            raise RuntimeError("The partial setup lacks its pinned source")
        actual = run(["git", "rev-parse", "HEAD"], source, environment, True).stdout.strip()
        if actual != REVISION:
            raise RuntimeError("The partial source revision differs")
    else:
        run(["git", "clone", "--no-checkout", "https://github.com/hlxr89/SemantEq.git", source], state, environment)
        run(["git", "checkout", "--detach", REVISION], source, environment)
    if (source / "lean-toolchain").read_text().strip() != LEAN:
        raise RuntimeError("The upstream Lean pin differs")
    manifest = json.loads((source / "lake-manifest.json").read_text())
    mathlib = next(package for package in manifest["packages"] if package["name"] == "mathlib")
    if mathlib["rev"] != MATHLIB:
        raise RuntimeError("The upstream Mathlib pin differs")
    if not continuing:
        run(["elan", "toolchain", "install", LEAN], source, environment)
    environment["ELAN_TOOLCHAIN"] = LEAN
    patch = ROOT / "src/validation/statement_audit/full-proof.json"
    prepare_patches(source, patch, environment, apply=not args.refresh_receipt)
    lean = Path(run(["elan", "which", "lean"], source, environment, True).stdout.strip()).resolve(strict=True)
    if not lean.is_relative_to((state / "elan/toolchains").resolve(strict=True)):
        raise RuntimeError("The Lean executable escaped the isolated toolchain root")
    if args.refresh_receipt:
        version = json.loads(previous_bytes)["lean_version"]
    else:
        version = run([lean, "--version"], source, environment, True).stdout.strip()
    if not version.startswith("Lean (version 4.30.0-rc1"):
        raise RuntimeError("The isolated Lean version differs")
    lake = lean.with_name("lake")
    if continuing:
        check_packages(source, manifest, environment)
    if not args.refresh_receipt:
        run([lake, "exe", "cache", "get", "Mathlib.Data.Nat.Basic", "Mathlib.Data.Int.Basic"], source, environment)
        run([lake, "build", "semanteq"], source, environment)
        lean_path = run([lake, "env", "printenv", "LEAN_PATH"], source, environment, True).stdout.strip()
    else:
        lean_path = json.loads(previous_bytes)["lean_path"]
    tracked = run(["git", "ls-files", "-z"], source, environment, True).stdout.split("\0")
    paths = [source / name for name in tracked if name]
    for package in manifest["packages"]:
        package_root = source / ".lake/packages" / package["name"]
        actual = run(["git", "rev-parse", "HEAD"], package_root, environment, True).stdout.strip()
        if actual != package["rev"]:
            raise RuntimeError("The dependency identity differs: " + package["name"])
        names = run(["git", "ls-files", "-z"], package_root, environment, True).stdout.split("\0")
        paths.extend(package_root / name for name in names if name)
    paths.extend([lean, lake, source / ".lake/build/bin/semanteq", patch])
    artifact_roots = [source / ".lake/build", lean.parent.parent / "lib"]
    artifact_roots.extend(source / ".lake/packages" / package["name"] / ".lake/build" for package in manifest["packages"])
    artifact_suffixes = (".olean", ".olean.server", ".olean.private", ".ir", ".ir.sig", ".so", ".dylib")
    for artifact_root in artifact_roots:
        paths.extend(path for path in sorted(artifact_root.rglob("*")) if path.is_file() and path.name.endswith(artifact_suffixes))
    files = canonical_inventory(paths)
    receipt = {
        "schema": 1, "semanteq": REVISION, "mathlib": MATHLIB,
        "lean_toolchain": LEAN, "source": str(source), "lean": str(lean),
        "lake": str(lake), "lean_path": lean_path,
        "lean_version": version,
        "patch_sha256": sha256(patch), "files": files,
        "licenses": {"semanteq": "Apache-2.0", "mathlib": "Apache-2.0", "lean": "Apache-2.0"},
    }
    if args.refresh_receipt:
        refresh_receipt(state, previous_bytes, receipt)
    else:
        with (state / "setup.json").open("x") as output:
            json.dump(receipt, output, indent=2)
            output.write("\n")
    print("Setup receipt: " + str(state / "setup.json"))


if __name__ == "__main__":
    main()

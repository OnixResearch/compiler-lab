"""Prepare source acquisition and the relibc artifact identity."""

import argparse
import hashlib
import json
from pathlib import Path
import tomllib


def vendor_lock(args):
    import tomli_w

    packages = {}
    for lock_path in args.locks:
        with lock_path.open("rb") as stream:
            lock = tomllib.load(stream)
        for package in lock["package"]:
            if "source" not in package:
                continue
            key = (package["name"], package["version"], package["source"])
            record = {field: package[field] for field in ("name", "version", "source")}
            if "checksum" in package:
                record["checksum"] = package["checksum"]
            if key in packages and packages[key] != record:
                raise ValueError(f"Conflicting acquisition identity: {key}")
            packages[key] = record
    # This lock serves only fetchCargoVendor. It does not replace either build lock.
    result = {"version": 4, "package": [packages[key] for key in sorted(packages)]}
    args.output.write_text(tomli_w.dumps(result), encoding="utf-8")


def identity(args):
    pins = json.loads(args.pins.read_text(encoding="utf-8"))
    paths = sorted(path for path in (args.sysroot / "include").rglob("*") if path.is_file())
    paths += [args.sysroot / "lib" / name for name in ("libc.a", "crt0.o", "crti.o", "crtn.o")]
    files = {}
    for path in paths:
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Expected a regular artifact: {path}")
        relative = path.relative_to(args.sysroot).as_posix()
        with path.open("rb") as stream:
            files[relative] = hashlib.file_digest(stream, "sha256").hexdigest()
    if "include/stdio.h" not in files:
        raise ValueError("The sysroot lacks include/stdio.h")
    manifest = {
        "schema": 1,
        "target": args.target,
        **{
            field: pins[field]
            for field in (
                "source_revision",
                "source_sha256",
                "allocator_revision",
                "allocator_sha256",
                "runtime_channel",
            )
        },
        "math_backend": "rust-libm",
        "files": files,
    }
    destination = args.sysroot / "share" / "compiler-lab" / "relibc.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    vendor = commands.add_parser("vendor-lock")
    vendor.add_argument("--output", type=Path, required=True)
    vendor.add_argument("locks", type=Path, nargs="+")
    vendor.set_defaults(action=vendor_lock)
    manifest = commands.add_parser("identity")
    manifest.add_argument("--pins", type=Path, required=True)
    manifest.add_argument("--sysroot", type=Path, required=True)
    manifest.add_argument("--target", required=True)
    manifest.set_defaults(action=identity)
    args = parser.parse_args()
    args.action(args)


if __name__ == "__main__":
    main()

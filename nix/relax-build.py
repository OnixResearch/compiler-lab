"""Write the identity manifest of the pinned Relax host package."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


def file_sha256(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected a regular file: {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def tree_sha256(root):
    """Hash a directory as sorted `<sha256>  <relative path>` lines; compiler-lab repeats this."""
    entries = []
    for path in root.rglob("*"):
        if path.is_symlink():
            raise ValueError(f"The tree holds a symbolic link: {path}")
        if path.is_dir():
            continue
        entries.append((path.relative_to(root).as_posix(), file_sha256(path)))
    entries.sort(key=lambda entry: entry[0].encode("utf-8"))
    text = "".join(f"{digest}  {relative}\n" for relative, digest in entries)
    return hashlib.sha256(text.encode("utf-8")).hexdigest(), len(entries)


def captured(command):
    result = subprocess.run(command, check=True, capture_output=True, text=True)
    return result.stdout


def identity(args):
    pins = json.loads(args.pins.read_text(encoding="utf-8"))
    host = args.out / "bin" / "compiler-lab-relax-host"
    std = args.source / "libs" / "relax" / "compiler" / "std"
    std_sha256, std_files = tree_sha256(std)
    provenance = captured([str(host), "--version"]).strip()
    if provenance != pins["relax_provenance"]:
        raise ValueError(f"The host reports {provenance!r}, not the pinned Relax provenance")
    host_source = {
        name: file_sha256(args.host_source / name)
        for name in ("Cargo.toml", "Cargo.lock", "src/main.rs")
    }
    manifest = {
        "schema": 1,
        "source_repository": pins["source_repository"],
        "source_revision": pins["source_revision"],
        "source_hash": pins["source_hash"],
        "source_path": str(args.source),
        "relax_provenance": provenance,
        "host": {
            "path": "bin/compiler-lab-relax-host",
            "sha256": file_sha256(host),
            "source": host_source,
        },
        "std": {"path": str(std), "tree_sha256": std_sha256, "files": std_files},
        "bootstrap": {
            "channel": pins["bootstrap_channel"],
            "rustc": captured([str(args.rustc), "-vV"]),
        },
        "target": args.target,
        "check_first_variable": pins["check_first_variable"],
        "licenses": [
            "share/licenses/compiler-lab-relax/LICENSE",
            "share/licenses/compiler-lab-relax/std-CREDITS.md",
        ],
    }
    destination = args.out / "share" / "compiler-lab" / "relax.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    write = commands.add_parser("identity")
    write.add_argument("--pins", type=Path, required=True)
    write.add_argument("--source", type=Path, required=True)
    write.add_argument("--host-source", type=Path, required=True)
    write.add_argument("--rustc", type=Path, required=True)
    write.add_argument("--target", required=True)
    write.add_argument("--out", type=Path, required=True)
    write.set_defaults(run=identity)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()

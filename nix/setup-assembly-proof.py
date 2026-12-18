#!/usr/bin/env python3
"""Prepare pinned HOL Light and the selected s2n AArch64 model.

This command prepares tools. It does not prove compiler output.
Use a new output directory. The command preserves upstream source notices.
"""

import argparse
import base64
import hashlib
import json
import platform
from pathlib import Path, PurePosixPath
import subprocess
import tarfile


NIXPKGS = "f205b5574fd0cb7da5b702a2da51507b7f4fdd1b"
HOL = "d30e8239887b2348a063f82232a864de1cc2df15"
MODEL, MODEL_ARCHIVE_SRI = (
    ("5e2c9de8192c93396847692f7626d8d8ecee958c",
     "sha256-i8lPYiG8qAJ2Rfs7/F2UNxUURfGvmb17xvUKxnJ9NiU=")
    if platform.machine().lower() in ("aarch64", "arm64")
    else ("330672965f9ee29eaa27df14c484806d7b8ef0bc",
          "sha256-ZPEAPhhIFJgi6cu7H2Ap4PnrqdOCg/x98xfXLwjjm10=")
)
SOURCES = [
    ("jrh13/hol-light", HOL, "sha256-WIUEOM9AtgZi14kRtE4ez0BsDgDv1xpxP7zpAgUx/6Q="),
    ("awslabs/s2n-bignum", MODEL, MODEL_ARCHIVE_SRI),
]
CHECKER_SOURCE = (Path(__file__).resolve().parent.parent
                  / "src/validation/assembly_proof/checker.rs")
CHECKER_PREFIX = 'pub const EXPRESSION: &str = r#"'
CHECKER_SUFFIX = '"#;\n'
checker_source = CHECKER_SOURCE.read_text()
if not checker_source.startswith(CHECKER_PREFIX) or not checker_source.endswith(CHECKER_SUFFIX):
    raise RuntimeError("The checker expression source has an invalid declaration")
CHECKER_EXPRESSION = checker_source[len(CHECKER_PREFIX):-len(CHECKER_SUFFIX)]
NIX = ["nix", "--extra-experimental-features", "nix-command flakes"]


def command(arguments, *, capture=False):
    return subprocess.run(
        arguments, check=True, text=True, timeout=600,
        stdout=subprocess.PIPE if capture else None,
    )


def extract_source(archive, out, root):
    with tarfile.open(archive, "r:gz") as bundle:
        members = bundle.getmembers()
        if len(members) > 32768:
            raise RuntimeError("The source file count exceeds the limit")
        total = 0
        names = set()
        for member in members:
            path = PurePosixPath(member.name)
            if (path.is_absolute() or ".." in path.parts or not path.parts
                    or path.parts[0] != root or "\\" in member.name):
                raise RuntimeError("The archive path is invalid")
            if not (member.isfile() or member.isdir()) or path in names:
                raise RuntimeError("The archive has a link, special file, or duplicate")
            if member.size < 0 or member.size > 64 * 1024 * 1024:
                raise RuntimeError("The source file size exceeds the limit")
            total += member.size
            if total > 512 * 1024 * 1024:
                raise RuntimeError("The source size exceeds the limit")
            names.add(path)
        for member in members:
            target = out.joinpath(*PurePosixPath(member.name).parts)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with bundle.extractfile(member) as source, target.open("xb") as destination:
                    for block in iter(lambda: source.read(1024 * 1024), b""):
                        destination.write(block)
                target.chmod(0o755 if member.mode & 0o111 else 0o644)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    out = args.out.resolve()
    evidence = {"schema": 2, "proof_accepted": False, "nixpkgs": NIXPKGS, "sources": []}
    for repository, revision, expected in SOURCES:
        url = f"https://codeload.github.com/{repository}/tar.gz/{revision}"
        result = command(NIX + ["store", "prefetch-file", "--json", url], capture=True)
        source = json.loads(result.stdout)
        if source["hash"] != expected:
            raise RuntimeError("The source archive hash differs")
        archive = out / (revision + ".tar.gz")
        digest = hashlib.sha256()
        with Path(source["storePath"]).open("rb") as stream, archive.open("xb") as retained:
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
                retained.write(block)
        if "sha256-" + base64.b64encode(digest.digest()).decode("ascii") != expected:
            raise RuntimeError("The local source archive hash differs")
        root = repository.split("/")[1] + "-" + revision
        extract_source(archive, out, root)
        evidence["sources"].append({
            "repository": repository, "revision": revision, "hash": expected,
            "archive": str(archive), "source": str(out / root),
        })
    setup = NIX + ["build", "--impure", "--json", "--out-link", str(out / "checker"),
                   "--expr", CHECKER_EXPRESSION]
    result = json.loads(command(setup, capture=True).stdout)
    if len(result) != 1 or set(result[0]["outputs"]) != {"out"}:
        raise RuntimeError("The checker build returned an invalid output set")
    checker = Path(result[0]["outputs"]["out"]).resolve(strict=True)
    command(NIX + ["store", "verify", "--recursive", "--no-trust", str(checker)])
    evidence["checker"] = str(checker)
    evidence["checker_expression_sha256"] = hashlib.sha256(CHECKER_EXPRESSION.encode()).hexdigest()
    evidence["setup_command"] = setup
    (out / "setup.json").write_text(json.dumps(evidence, indent=2) + "\n")
    print(f"Authenticated HOL checker: {checker}")
    print("No artifact proof or certificate check ran.")


if __name__ == "__main__":
    main()

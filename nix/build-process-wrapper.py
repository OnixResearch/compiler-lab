#!/usr/bin/env python3
"""Build the rules_rs process wrapper with the host Cargo, without Bazel."""

import argparse
import hashlib
import json
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
from pathlib import Path

RULES_RUST_URL = (
    "https://github.com/hermeticbuild/rules_rust/releases/download/"
    "source-0ff2996ca9267312baab2c2c16040561a8a649bb/"
    "rules_rust-0ff2996ca9267312baab2c2c16040561a8a649bb.tar.gz"
)
RULES_RUST_SHA256 = "439e4522c27ea15297ae3653bd001a1f66138c83eaff75f5aa863f9523c748ba"


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--cargo", type=Path)
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists():
        raise SystemExit(f"The output path already exists at {out}")
    out.parent.mkdir(parents=True, exist_ok=True)
    cargo = str(args.cargo) if args.cargo else shutil.which("cargo")
    if not cargo:
        raise SystemExit("Cargo is absent")
    with tempfile.TemporaryDirectory(prefix="process-wrapper-") as directory:
        root = Path(directory)
        archive = args.archive
        if archive is None:
            archive = root / "rules_rust.tar.gz"
            with urllib.request.urlopen(RULES_RUST_URL) as response, archive.open("wb") as output:
                shutil.copyfileobj(response, output)
        if sha256(archive) != RULES_RUST_SHA256:
            raise SystemExit("The rules_rust archive digest does not match the pin")
        crate = root / "crate"
        source = crate / "src"
        source.mkdir(parents=True)
        with tarfile.open(archive, "r:gz") as tar:
            for member in tar.getmembers():
                if "/util/process_wrapper/" not in member.name or not member.name.endswith(".rs"):
                    continue
                data = tar.extractfile(member)
                if data is None:
                    continue
                (source / Path(member.name).name).write_bytes(data.read())
        (crate / "Cargo.toml").write_text(
            "[package]\n"
            "name = \"process_wrapper\"\n"
            "version = \"0.0.0\"\n"
            "edition = \"2018\"\n"
            "\n"
            "[dependencies]\n"
            "tinyjson = \"=2.5.1\"\n"
            "\n"
            "[profile.release]\n"
            "strip = \"symbols\"\n"
        )
        version = subprocess.run(
            [cargo, "--version"], capture_output=True, text=True
        ).stdout.strip()
        build = subprocess.run(
            [
                cargo,
                "build",
                "--release",
                "--message-format=json",
                "--manifest-path",
                str(crate / "Cargo.toml"),
            ],
            capture_output=True,
            text=True,
        )
        if build.returncode != 0:
            print(build.stderr)
            return 1
        binary = None
        for line in build.stdout.splitlines():
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            if message.get("reason") != "compiler-artifact":
                continue
            target = message.get("target") or {}
            if target.get("name") != "process_wrapper":
                continue
            if "bin" not in (target.get("kind") or []):
                continue
            executable = message.get("executable")
            if executable:
                binary = Path(executable)
        if binary is None or not binary.is_file():
            print(build.stderr)
            raise SystemExit("Cargo did not produce the process wrapper")
        shutil.copyfile(binary, out)
        out.chmod(0o755)
        receipt = {
            "schema": 1,
            "kind": "rules-rs-process-wrapper",
            "source": RULES_RUST_URL,
            "source_sha256": RULES_RUST_SHA256,
            "cargo": version,
            "cargo_build": {"exit_code": build.returncode, "stderr_tail": build.stderr.strip().splitlines()[-3:]},
            "binary": str(out),
            "binary_sha256": sha256(out),
            "source_files": sorted(path.name for path in source.iterdir()),
        }
        out.with_suffix(".json").write_text(json.dumps(receipt, indent=2) + "\n")
        print(f"binary: {out}")
        print(f"sha256: {receipt['binary_sha256']}")
    return 0


if __name__ == "__main__":
    import sys

    sys.exit(main())

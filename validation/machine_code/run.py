#!/usr/bin/env python3
"""Record the machine-code reading gate for the lab-owned ELF."""

import argparse
import datetime as dt
import hashlib
import json
import platform
import shutil
import subprocess
import sys
from pathlib import Path

MODEL = "gpt-6.1-sol"
CODEX_VERSION = "0.166.0"
BUILD = (
    "zig cc -target x86_64-linux-musl -nostdlib -static "
    "-fno-stack-protector -fno-pie -no-pie -Os -Wl,--build-id=none "
    "-o wordcount.elf wordcount.c"
)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(command):
    return subprocess.run(command, capture_output=True, text=True)


def elf_facts(path):
    data = path.read_bytes()
    if data[:4] != b"\x7fELF":
        raise SystemExit("The artifact is not an ELF file")
    return {
        "class": data[4],
        "data": data[5],
        "type": int.from_bytes(data[16:18], "little"),
        "machine": int.from_bytes(data[18:20], "little"),
        "entry": int.from_bytes(data[24:32], "little"),
    }


def model_gate():
    codex = shutil.which("codex")
    version = None
    if codex is not None:
        version = run([codex, "--version"]).stdout.strip()
    if codex is None:
        reason = "The Codex CLI is not installed."
    elif CODEX_VERSION not in version:
        reason = f"The Codex CLI version is {version}, not {CODEX_VERSION}."
    else:
        reason = "No no-tools one-shot invocation harness is configured."
    return {
        "model": MODEL,
        "required_codex": CODEX_VERSION,
        "codex_present": codex is not None,
        "codex_version": version,
        "available": False,
        "attempted": False,
        "reason": reason,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        type=Path,
        default=Path(__file__).with_name("receipt.json"),
    )
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    elf = root / "wordcount.elf"
    source = root / "wordcount.c"
    facts = root / "facts.json"
    if not elf.is_file() or not source.is_file() or not facts.is_file():
        raise SystemExit("The ELF, source, and facts file are required")
    header = elf_facts(elf)
    if header["class"] != 2 or header["data"] != 1:
        raise SystemExit("The ELF is not 64-bit little-endian")
    if header["type"] != 2 or header["machine"] != 62:
        raise SystemExit("The ELF is not a static x86-64 executable")
    zig = run(["zig", "version"]).stdout.strip()
    file_output = run(["file", str(elf)]).stdout.strip()
    gate = model_gate()
    receipt = {
        "schema": 1,
        "compiler_lab_revision": run(["git", "-C", str(root.parent.parent), "rev-parse", "HEAD"])
        .stdout.strip(),
        "issue": 275,
        "source": {
            "post": "https://sgiannopoulos.github.io/blog/machine-code-programming/",
            "site_repo": "https://github.com/sgiannopoulos/sgiannopoulos.github.io",
            "site_revision": "22dc86b4b31529fd082b1cd8c5c4b591edd8c0f8",
            "license": "undeclared",
        },
        "artifact": {
            "name": "wordcount.elf",
            "bytes": elf.stat().st_size,
            "sha256": sha256(elf),
            "source": "wordcount.c",
            "source_sha256": sha256(source),
            "facts": "facts.json",
            "facts_sha256": sha256(facts),
            "compiler": "zig cc",
            "compiler_version": zig,
            "target": "x86_64-linux-musl",
            "build": BUILD,
            "file_output": file_output,
            "header": header,
        },
        "model_gate": gate,
        "outcome": "unsupported",
        "execution": "not run. No x86-64 Linux runner or qemu-x86_64 is available.",
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "limitations": [
            "The named model and no-tools harness are not available.",
            "The lab built the ELF and registered the facts before any model call.",
            "The ELF was not executed because no x86-64 Linux runner is available.",
            "The facts are an authored rubric, not a proof of the ELF behavior.",
            "The writing arm and hidden tests are out of scope.",
            "The authors' unlicensed benign artifacts are not vendored.",
            "The authors' malware sample is out of scope.",
        ],
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"artifact: {receipt['artifact']['bytes']} bytes, {receipt['artifact']['sha256']}")
    print(f"model: {gate['reason']}")
    print(f"outcome: {receipt['outcome']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

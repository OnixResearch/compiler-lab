#!/usr/bin/env python3
"""Pin every lane tool as a project-owned GC root and record its identity.

Run: python3 nix/setup-lane-tools.py
The command needs nix, git, and this repository on a clean or dirty worktree.
It writes one out-link per tool under .tools/lane-tools and one manifest.

A lane reads a tool from PATH, and nix garbage-collects a path that no GC root
holds. One lost CHICKEN store path stopped a ready lane run during issue 56.
This command gives every tool an out-link, so the closure survives collection,
and records the resolved path and version of each binary in one manifest.
"""

import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
STATE = ROOT / ".tools/lane-tools"
MANIFEST = STATE / "manifest.json"

# Each entry is one flake attribute and the binaries that lanes call from it.
TOOLS = {
    "rust": ["rustc", "cargo"],
    "swift": ["swiftc"],
    "kotlin": ["kotlinc"],
    "jdk": ["java", "javac"],
    "zig": ["zig"],
    "go": ["go"],
    "ocaml": ["ocamlopt"],
    "ocamlfind": ["ocamlfind"],
    "zarith": [],
    "rocq": ["coqc"],
    "rocq-stdlib": [],
    "fstar": ["fstar.exe"],
    "haskell": ["ghc"],
    "nodejs": ["node"],
    "gcc": ["gcc", "cc"],
    "clang": ["clang"],
    "bend": ["bend"],
    "iverilog": ["iverilog", "vvp"],
    "verilator": ["verilator"],
    "souffle": ["souffle"],
    "swipl": ["swipl"],
    "scryer-prolog": ["scryer-prolog"],
    "trealla": ["tpl"],
    "chicken": ["csc", "csi"],
    "make": ["make"],
    "python3": ["python3"],
    "cctools": ["install_name_tool"],
}

VERSION_FLAGS = {
    "bend": ["--help"],
    "clang": ["--version"],
    "csc": ["-version"],
    "csi": ["-version"],
    "fstar.exe": ["--version"],
    "gcc": ["--version"],
    "ghc": ["--version"],
    "go": ["version"],
    "iverilog": ["-V"],
    "java": ["-version"],
    "javac": ["-version"],

    "kotlinc": ["-version"],
    "make": ["--version"],
    "python3": ["--version"],
    "node": ["--version"],
    "ocamlfind": ["printconf"],
    "ocamlopt": ["-version"],
    "rustc": ["--version"],
    "scryer-prolog": ["--version"],
    "souffle": ["--version"],
    "swiftc": ["--version"],
    "swipl": ["--version"],
    "tpl": ["--version"],
    "verilator": ["--version"],
    "vvp": ["-V"],
    "zig": ["version"],
}

# Some tools print their version and then exit non-zero on a version query.
ACCEPT_NONZERO = {"kotlinc", "java", "javac", "bend", "ocamlfind", "install_name_tool"}

# Some tools print a banner before the version, so find the line that names it.
LINE_MATCH = {"csc": "version", "csi": "version", "souffle": "version"}

# A banner line such as a row of dashes says nothing about the version.
def useful_line(line):
    return any(character.isalnum() for character in line)


def version_line(text, binary=""):
    lines = [line.strip() for line in text.splitlines()]
    needle = LINE_MATCH.get(binary)
    if needle:
        for line in lines:
            if needle in line.lower():
                return line[:200]
    for line in lines:
        if useful_line(line) and any(character.isdigit() for character in line):
            return line[:200]
    for line in lines:
        if useful_line(line):
            return line[:200]
    return text.strip()[:200]


def command(args, capture=False, merge_stderr=True):
    return subprocess.run(
        [str(arg) for arg in args],
        cwd=ROOT,
        check=True,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=(subprocess.STDOUT if merge_stderr else None) if capture else None,
    )


def declared_names():
    """Read the tool names from nix/lane-tools.nix, so this table cannot drift."""
    # nix writes warnings on stderr, so keep the streams apart to read the JSON.
    result = command(
        ["nix", "eval", "--json", ".#lane-tools", "--apply", "builtins.attrNames"],
        capture=True,
        merge_stderr=False,
    )
    return sorted(json.loads(result.stdout))


def build(name):
    out_link = STATE / name
    command(["nix", "build", "--out-link", out_link, f".#lane-tools.{name}"])
    return out_link.resolve()


def identity(out_link, binary):
    path = out_link / "bin" / binary
    record = {"requested": binary, "path": None, "version": None}
    if not path.exists():
        record["path"] = str(path)
        record["version"] = "absent: this package does not provide the binary"
        return record
    record["path"] = str(path)
    flags = VERSION_FLAGS.get(binary, ["--version"])
    try:
        result = command([path, *flags], capture=True)
        record["version"] = version_line(result.stdout or "", binary)
        record["version_exit_status"] = result.returncode
    except subprocess.CalledProcessError as error:
        if binary in ACCEPT_NONZERO and error.stdout:
            record["version"] = version_line(error.stdout, binary)
            record["version_exit_status"] = error.returncode
        else:
            record["version"] = f"version probe failed: {error}"
    return record


def main():
    declared = declared_names()
    known = sorted(TOOLS)
    if declared != known:
        raise SystemExit(
            "nix/lane-tools.nix and this script disagree: "
            f"only in nix: {sorted(set(declared) - set(known))}, "
            f"only here: {sorted(set(known) - set(declared))}"
        )
    STATE.mkdir(parents=True, exist_ok=True)
    manifest = {"schema": 1, "tools": {}}
    for name, binaries in TOOLS.items():
        out_link = build(name)
        manifest["tools"][name] = {
            "out_link": str(out_link),
            "binaries": {binary: identity(out_link, binary) for binary in binaries},
        }
    report = command(["git", "rev-parse", "HEAD"], capture=True)
    manifest["repository_head"] = (report.stdout or "").strip()
    MANIFEST.write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"Pinned {len(manifest['tools'])} lane tools under {STATE}")
    print(f"Manifest: {MANIFEST}")


if __name__ == "__main__":
    main()

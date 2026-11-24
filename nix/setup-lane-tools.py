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

import argparse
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
    "llvm": ["FileCheck", "llvm-profdata", "llvm-cov"],
    "llvm-dev": ["llvm-config"],
    "llvm-merged": ["llvm-config", "llvm-profdata", "llvm-cov", "FileCheck"],
    "cmake": ["cmake"],
    "ninja": ["ninja"],
    "lldb": ["lldb"],
    "bend": ["bend"],
    "iverilog": ["iverilog", "vvp"],
    "verilator": ["verilator"],
    "yosys": ["yosys"],
    "sv2v": ["sv2v"],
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


def version_identity(line, store_name):
    """Add the store name when the probe printed no digit, so drift stays detectable."""
    if any(character.isdigit() for character in line):
        return line
    return f"{line} (store {store_name})"


def command(args, capture=False, merge_stderr=True):
    return subprocess.run(
        [str(arg) for arg in args],
        cwd=ROOT,
        check=True,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=(subprocess.STDOUT if merge_stderr else None) if capture else None,
    )


def host_system():
    """The host system identifier that the laneTools output uses as its first key."""
    return command(
        ["nix", "eval", "--raw", "--impure", "--expr", "builtins.currentSystem"],
        capture=True,
        merge_stderr=False,
    ).stdout.strip()


def declared_names():
    """Read the tool names from nix/lane-tools.nix, so this table cannot drift."""
    # nix writes warnings on stderr, so keep the streams apart to read the JSON.
    host = host_system()
    result = command(
        ["nix", "eval", "--json", "--apply", "builtins.attrNames", f".#laneTools.{host}"],
        capture=True,
        merge_stderr=False,
    )
    return sorted(json.loads(result.stdout))


def build(name):
    out_link = STATE / name
    command(["nix", "build", "--out-link", out_link, f".#laneTools.{host_system()}.{name}"])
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
        record["version"] = version_line(result.stdout or "", binary).replace(str(path), binary)
        record["version_exit_status"] = result.returncode
    except subprocess.CalledProcessError as error:
        if binary in ACCEPT_NONZERO and error.stdout:
            record["version"] = version_line(error.stdout, binary).replace(str(path), binary)
            record["version_exit_status"] = error.returncode
        else:
            record["version"] = f"version probe failed: {error}"
    record["version"] = version_identity(record["version"], out_link.resolve().name)
    return record


def verify():
    """Compare the live out-links with the manifest, and fail on any drift."""
    if not MANIFEST.exists():
        raise SystemExit(f"No manifest at {MANIFEST}. Run this script without --verify first.")
    saved = json.loads(MANIFEST.read_text())
    drift = []
    for name, entry in saved["tools"].items():
        out_link = STATE / name
        if not out_link.exists():
            drift.append(f"{name}: the out-link is gone")
            continue
        resolved = str(out_link.resolve())
        if resolved != entry["out_link"]:
            drift.append(f"{name}: manifest says {entry['out_link']}, live path is {resolved}")
            continue
        declared = set(TOOLS.get(name, ()))
        recorded = set(entry["binaries"])
        if declared != recorded:
            drift.append(
                f"{name}: the script declares {sorted(declared)}, the manifest records {sorted(recorded)}"
            )
        for binary, record in entry["binaries"].items():
            live = identity(out_link, binary)
            if live["version"] != record["version"]:
                drift.append(
                    f"{name}/{binary}: manifest says {record['version']}, live version is {live['version']}"
                )
    if drift:
        raise SystemExit("Lane tool drift:\n" + "\n".join(drift))
    print(f"Verified {len(saved['tools'])} pinned lane tools, with no drift")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="compare the out-links with the manifest")
    arguments = parser.parse_args()
    if arguments.verify:
        verify()
        return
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

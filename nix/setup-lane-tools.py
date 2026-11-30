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
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
STATE = ROOT / ".tools/lane-tools"
MANIFEST = STATE / "manifest.json"

# Each entry names a flake attribute and its binaries on both Linux and Darwin.
COMMON_TOOLS = {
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
    "extraction-env": [],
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
}


def tools_for(system):
    if system.endswith("-darwin"):
        return {**COMMON_TOOLS, "cctools": ["install_name_tool"]}
    return COMMON_TOOLS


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


def version_line(text, path):
    # Remove the invocation path before digits or the length limit affect the label.
    text = text.replace(str(path), path.name)
    lines = [line.strip() for line in text.splitlines()]
    needle = LINE_MATCH.get(path.name)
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


def declared_outputs(system):
    """Read each package's selected output name from the host flake table."""
    # nix writes warnings on stderr, so keep the streams apart to read the JSON.
    result = command(
        ["nix", "eval", "--json", "--apply", "builtins.mapAttrs (_: p: p.outputName)", f".#laneTools.{system}"],
        capture=True,
        merge_stderr=False,
    )
    return json.loads(result.stdout)


def package_link(name, output):
    # Nix appends the output name to the link prefix for every output except `out`.
    return STATE / (name if output == "out" else f"{name}-{output}")


def build(system, name, output):
    command(
        ["nix", "build", "--out-link", STATE / name, f".#laneTools.{system}.{name}^{output}"],
        capture=True,
        merge_stderr=False,
    )
    return package_link(name, output).resolve(strict=True)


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
        record["version"] = version_line(result.stdout or "", path)
        record["version_exit_status"] = result.returncode
    except subprocess.CalledProcessError as error:
        if binary in ACCEPT_NONZERO and error.stdout:
            record["version"] = version_line(error.stdout, path)
            record["version_exit_status"] = error.returncode
        else:
            record["version"] = f"version probe failed: {error}"
    record["version"] = version_identity(record["version"], out_link.resolve().name)
    return record


def verify(tools, outputs):
    """Check the host tool set, then compare each recorded pin with its live out-link."""
    if not MANIFEST.exists():
        raise SystemExit(f"No manifest at {MANIFEST}. Run this script without --verify first.")
    saved = json.loads(MANIFEST.read_text())
    recorded_tools = saved["tools"].keys()
    if tools.keys() != recorded_tools:
        raise SystemExit(
            "Lane tool drift:\n"
            f"missing tools: {sorted(tools.keys() - recorded_tools)}, "
            f"unexpected tools: {sorted(recorded_tools - tools.keys())}"
        )
    drift = []
    for name, entry in saved["tools"].items():
        out_link = package_link(name, outputs[name])
        if not out_link.exists():
            drift.append(f"{name}: the out-link is gone")
            continue
        resolved = out_link.resolve()
        if str(resolved) != entry["out_link"]:
            drift.append(f"{name}: manifest says {entry['out_link']}, live path is {resolved}")
            continue
        declared = set(tools[name])
        recorded = set(entry["binaries"])
        if declared != recorded:
            drift.append(
                f"{name}: the script declares {sorted(declared)}, the manifest records {sorted(recorded)}"
            )
            continue
        for binary, record in entry["binaries"].items():
            live = identity(resolved, binary)
            if live["version"] != record["version"]:
                drift.append(
                    f"{name}/{binary}: manifest says {record['version']}, live version is {live['version']}"
                )
    if drift:
        raise SystemExit("Lane tool drift:\n" + "\n".join(drift))
    return saved


def pin(system, tools, outputs):
    STATE.mkdir(parents=True, exist_ok=True)
    manifest = {"schema": 1, "tools": {}}
    for name, binaries in tools.items():
        out_link = build(system, name, outputs[name])
        manifest["tools"][name] = {
            "out_link": str(out_link),
            "binaries": {binary: identity(out_link, binary) for binary in binaries},
        }
    report = command(["git", "rev-parse", "HEAD"], capture=True)
    manifest["repository_head"] = (report.stdout or "").strip()
    MANIFEST.write_text(json.dumps(manifest, indent=2) + "\n")
    return manifest


def runner_path(records, required):
    bins = (Path(records[name]["out_link"]) / "bin" for name in sorted(records))
    directories = [str(directory) for directory in bins if directory.is_dir()]
    pinned = os.pathsep.join(directories)
    for name in required:
        if Path(name).name != name or not shutil.which(name, path=pinned):
            raise SystemExit(f"{name} is absent from the recorded lane package outputs")
    # System utilities stay available, but they cannot satisfy a required lane command.
    return os.pathsep.join([*directories, "/usr/bin", "/bin", "/usr/sbin", "/sbin"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument(
        "--verify", action="store_true", help="check the host tool set and compare the out-links with the manifest"
    )
    modes.add_argument(
        "--runner-path", nargs="+", metavar="COMMAND",
        help="verify existing pins or install missing state, then print the PATH for the required commands",
    )
    arguments = parser.parse_args()
    system = host_system()
    tools = tools_for(system)
    outputs = declared_outputs(system)
    if outputs.keys() != tools.keys():
        raise SystemExit(
            f"laneTools.{system} and this script disagree: "
            f"only in nix: {sorted(outputs.keys() - tools.keys())}, "
            f"only here: {sorted(tools.keys() - outputs.keys())}"
        )
    status = sys.stderr if arguments.runner_path else sys.stdout
    if arguments.verify or (arguments.runner_path and MANIFEST.exists()):
        manifest = verify(tools, outputs)
        print(f"Verified {len(tools)} pinned lane tools, with no drift", file=status)
    else:
        manifest = pin(system, tools, outputs)
        print(f"Pinned {len(tools)} lane tools under {STATE}", file=status)
        print(f"Manifest: {MANIFEST}", file=status)
    if arguments.runner_path:
        print(runner_path(manifest["tools"], arguments.runner_path))


if __name__ == "__main__":
    main()

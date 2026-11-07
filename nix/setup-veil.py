#!/usr/bin/env python3
"""Prepare pinned Veil 2.0 and run the repair acceptance checks.

Run: python3 nix/setup-veil.py
The command uses local execution and public downloads only.
The command keeps every toolchain inside the output directory.
The command fails closed when the pinned revision or the Lean toolchain drifts.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parent.parent
VEIL = "57447722e7f25f06c75cff8735d10d41697afc14"
VEIL_URL = "https://github.com/verse-lab/veil"
LEAN = "leanprover/lean4:v4.35.0"
TOOLCHAIN = "lean-toolchain"
CHECKS = [
    "RepairAcceptance",
    "RepairAcceptanceUnsafe",
    "RepairAcceptanceUnsafeCount",
    "RepairAcceptanceProof",
    "CacheDecisionRun",
    "CacheDecisionStale",
    "CacheDecisionStaleCount",
    "ConcurrentBuildCacheRun",
    "ConcurrentBuildCacheUnsealed",
    "ConcurrentBuildCacheUnsealedCount",
]
MODELS = ROOT / "validation/veil"


class Stop(RuntimeError):
    pass


def run(args, cwd, env, capture=True):
    started = time.monotonic()
    result = subprocess.run(
        [str(arg) for arg in args], cwd=cwd, env=env, text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.STDOUT if capture else None,
    )
    elapsed = int((time.monotonic() - started) * 1000)
    maxrss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    return result, elapsed, maxrss


def checked(args, cwd, env):
    result, elapsed, maxrss = run(args, cwd, env)
    if result.returncode != 0:
        tail = (result.stdout or "")[-4000:]
        raise Stop(f"{args[0]} failed with code {result.returncode}:\n{tail}")
    return result.stdout or "", elapsed, maxrss


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def source_tree(state):
    tree = state / "source"
    if tree.exists():
        return tree
    tree.mkdir(parents=True)
    env = os.environ.copy()
    checked(["git", "init", "--quiet"], tree, env)
    checked(["git", "remote", "add", "origin", VEIL_URL], tree, env)
    checked(["git", "fetch", "--quiet", "--depth", "1", "origin", VEIL], tree, env)
    checked(["git", "checkout", "--quiet", "FETCH_HEAD"], tree, env)
    return tree


def verify_pins(tree, env):
    head, _, _ = checked(["git", "rev-parse", "HEAD"], tree, env)
    head = head.strip()
    if head != VEIL:
        raise Stop(f"Veil revision drift: expected {VEIL}, found {head}")
    toolchain = tree / TOOLCHAIN
    if not toolchain.is_file():
        raise Stop(f"The pinned Veil source has no {TOOLCHAIN} file")
    pinned = toolchain.read_text().strip()
    if pinned != LEAN:
        raise Stop(f"Lean toolchain drift: expected {LEAN}, found {pinned}")
    return head, pinned


def setup_lean(state, env):
    elan = shutil.which("elan") or str(Path.home() / ".elan/bin/elan")
    if not Path(elan).is_file():
        raise Stop("The host has no elan. Install elan to pin the Lean toolchain.")
    env = dict(env)
    env["ELAN_HOME"] = str(state / "elan")
    checked([elan, "toolchain", "install", LEAN], state, env)
    name = "leanprover--lean4---" + LEAN.rsplit(":", 1)[-1]
    lake = state / "elan/toolchains" / name / "bin/lake"
    if not lake.is_file():
        raise Stop(f"The pinned Lean toolchain has no lake at {lake}")
    env["PATH"] = str(lake.parent) + os.pathsep + str(Path(elan).parent) + os.pathsep + env.get("PATH", "")
    return lake, env


def repair_cvc5(tree):
    """The pinned cvc5 prebuild unpacks a zip with tar on Darwin, which fails."""
    package = tree / ".lake/packages/cvc5"
    archive = package / "cvc5-macOS-arm64-static.zip"
    library = package / "cvc5-macOS-arm64-static/lib"
    if archive.is_file() and not library.is_dir():
        checked(["unzip", "-q", "-o", archive.name, "-d", "."], package, os.environ.copy())
        archive.unlink()


def widget(tree, env):
    """A quiet Lake process loses a descriptor, so build the widget directly."""
    npm = shutil.which("npm")
    if npm is None:
        raise Stop("The host has no npm. Install Node.js 24 to build the Veil widget.")
    checked([npm, "clean-install"], tree / "widget", env)
    checked([npm, "run", "build"], tree / "widget", env)


def build(tree, lake, env):
    widget(tree, env)
    result, _, _ = run([lake, "build"], tree, env)
    if result.returncode != 0:
        repair_cvc5(tree)
        checked([lake, "build"], tree, env)


def copy_checks(tree):
    target = tree / "Check"
    target.mkdir(exist_ok=True)
    for name in CHECKS:
        shutil.copyfile(MODELS / f"{name}.lean", target / f"{name}.lean")


def cvc5_dynlib(tree):
    lib = tree / ".lake/packages/cvc5/.lake/build/lib/libcvc5_cvc5.dylib"
    if not lib.is_file():
        raise Stop(f"The pinned Veil build has no cvc5 library at {lib}")
    return lib


def peak_memory(command, cwd, env):
    """Measure one check's peak memory, which the child high-water mark cannot."""
    time_tool = Path("/usr/bin/time")
    if not time_tool.is_file():
        return None
    flag = "-l" if sys.platform == "darwin" else "-v"
    result, _, _ = run([time_tool, flag, *command], cwd, env)
    text = result.stdout or ""
    if sys.platform == "darwin":
        for line in text.splitlines():
            if "maximum resident set size" in line:
                return int(line.split()[0]) // 1024
        return None
    for line in text.splitlines():
        if "Maximum resident set size" in line:
            return int(line.split(":")[-1].strip())
    return None


def check(tree, lake, env, name, evidence):
    source = tree / "Check" / f"{name}.lean"
    lib = cvc5_dynlib(tree)
    command = [lake, "env", "lean", f"--load-dynlib={lib}", f"Check/{name}.lean"]
    peak = peak_memory(command, tree, env)
    result, elapsed, maxrss = run(command, tree, env)
    report = {
        "schema": 1,
        "check": name,
        "command": [str(arg) for arg in command],
        "exit_code": result.returncode,
        "elapsed_ms": elapsed,
        "max_rss_kib": maxrss,
        "peak_rss_kib": peak,
        "stdout": result.stdout,
        "source": str(source),
        "source_sha256": sha256(source),
    }
    (evidence / f"{name}.json").write_text(json.dumps(report, indent=2) + "\n")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / ".tools/veil-issue52")
    parser.add_argument("--evidence", type=Path, default=ROOT / "runs/veil-repair-acceptance")
    args = parser.parse_args()
    state = args.out.resolve()
    state.mkdir(parents=True, exist_ok=True)
    evidence = args.evidence.resolve()
    evidence.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env["MATHLIB_NO_CACHE_ON_UPDATE"] = "1"
    tree = source_tree(state)
    try:
        head, toolchain = verify_pins(tree, env)
    except Stop as error:
        (evidence / "failure.json").write_text(json.dumps({"error": str(error)}, indent=2) + "\n")
        raise
    lake, env = setup_lean(state, env)
    try:
        build(tree, lake, env)
    except Stop as error:
        (evidence / "failure.json").write_text(json.dumps({"error": str(error)}, indent=2) + "\n")
        raise
    copy_checks(tree)
    identity = {
        "schema": 1,
        "veil_revision": head,
        "veil_url": VEIL_URL,
        "lean_toolchain": toolchain,
        "lake": str(lake),
        "lake_manifest_sha256": sha256(tree / "lake-manifest.json"),
        "lean_toolchain_file_sha256": sha256(tree / TOOLCHAIN),
        "cvc5_library_sha256": sha256(cvc5_dynlib(tree)),
        "checks": {},
    }
    for name in CHECKS:
        report = check(tree, lake, env, name, evidence)
        identity["checks"][name] = {
            "exit_code": report["exit_code"],
            "elapsed_ms": report["elapsed_ms"],
            "max_rss_kib": report["max_rss_kib"],
            "peak_rss_kib": report["peak_rss_kib"],
            "source_sha256": report["source_sha256"],
        }
    (evidence / "identity.json").write_text(json.dumps(identity, indent=2) + "\n")
    print(json.dumps(identity["checks"], indent=1))


if __name__ == "__main__":
    try:
        main()
    except Stop as error:
        print(error)
        sys.exit(1)

#!/usr/bin/env python3
"""Run a bounded YARPGen differential corpus on one declared compiler profile."""

import argparse
import datetime as dt
import hashlib
import json
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

REVISION = "a65fa1d79f9860546a858f14733a1621c9c01c84"
REPOSITORY = "https://github.com/intel/yarpgen"
FILES = ("driver.cpp", "func.cpp", "init.h")
FLAGS = ("-std=c++17", "-w")
OPT_LEVELS = ("-O0", "-O2")
DIGITS = re.compile(r"\d+\Z")
LIMITATIONS = [
    "The first arm runs on arm64 macOS, not the proposed x86-64 Linux target.",
    "The host cannot link the default array profile, so max-array-dims is 1.",
    "No GCC arm ran on this host.",
    "A checksum agreement covers one observer, not all program state.",
    "A discrepancy is not automatically a compiler defect.",
    "The corpus is small and is not a coverage or defect-count claim.",
]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def run(command, cwd, timeout_ms):
    try:
        proc = subprocess.run(
            [str(item) for item in command],
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=timeout_ms / 1000,
        )
    except subprocess.TimeoutExpired:
        return {
            "status": "timeout",
            "exit": None,
            "signal": None,
            "stdout": "",
            "stderr": "",
        }
    if proc.returncode == 0:
        status, signal = "success", None
    elif proc.returncode < 0:
        status, signal = "signal", -proc.returncode
    else:
        status, signal = "failure", None
    return {
        "status": status,
        "exit": proc.returncode,
        "signal": signal,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
    }


def binary_identity(path):
    return {"path": str(path), "sha256": digest(Path(path).read_bytes())}


def compiler_identity(clangxx):
    clang_version = run([clangxx, "--version"], Path.cwd(), 30000)
    target = run([clangxx, "-dumpmachine"], Path.cwd(), 30000)
    macros = run([clangxx, "-dM", "-E", "-x", "c++", "/dev/null"], Path.cwd(), 30000)
    values = {}
    for line in macros["stdout"].splitlines():
        parts = line.split()
        if len(parts) == 3:
            values[parts[1]] = parts[2]
    return {
        "version": clang_version["stdout"].splitlines()[0],
        "target": target["stdout"].strip(),
        "pointer_width": values.get("__SIZEOF_POINTER__"),
        "long_width": values.get("__SIZEOF_LONG__"),
        "char_bit": values.get("__CHAR_BIT__"),
        "endian": values.get("__BYTE_ORDER__"),
        **binary_identity(clangxx),
    }


def identity(yarpgen, clangxx):
    gen_version = run([yarpgen, "--version"], Path.cwd(), 30000)
    return {
        "generator": {
            "repository": REPOSITORY,
            "revision": REVISION,
            "version": gen_version["stdout"].strip(),
            **binary_identity(yarpgen),
        },
        "compiler": compiler_identity(clangxx),
        "host": {"platform": platform.platform(), "machine": platform.machine()},
    }


def parse_hash(text):
    lines = text.splitlines()
    if len(lines) != 1:
        return None, "output-line-count"
    if not DIGITS.match(lines[0]):
        return None, "output-format"
    value = int(lines[0])
    if value >= 2**64:
        return None, "output-range"
    return value, None


def generate(yarpgen, seed, root, max_dims, timeout_ms):
    directory = root / f"seed-{seed:04d}"
    directory.mkdir(parents=True, exist_ok=True)
    process = run(
        [yarpgen, "-o", directory, "-s", str(seed), f"--max-array-dims={max_dims}"],
        root,
        timeout_ms,
    )
    files = {}
    for name in FILES:
        path = directory / name
        if path.is_file():
            files[name] = {"sha256": digest(path.read_bytes()), "bytes": path.stat().st_size}
    complete = process["status"] == "success" and set(files) == set(FILES)
    return {
        "status": "complete" if complete else "generation-failure",
        "process": process,
        "files": files,
    }


def compile_cell(clangxx, directory, opt, timeout_ms, compiler=None):
    binary = directory / f"out{opt}"
    command = [
        compiler or clangxx,
        opt,
        *FLAGS,
        "driver.cpp",
        "func.cpp",
        "-o",
        binary.name,
    ]
    process = run(command, directory, timeout_ms)
    cell = {"opt": opt, "command": [str(item) for item in command], "compile": process}
    if process["status"] == "success" and binary.is_file():
        cell["binary"] = {"sha256": digest(binary.read_bytes()), "bytes": binary.stat().st_size}
    elif process["status"] == "signal":
        cell["outcome"] = "compiler-crash"
    elif process["status"] == "failure":
        cell["outcome"] = "compile-failure"
    else:
        cell["outcome"] = "timeout"
    return cell


def execute_cell(directory, opt, timeout_ms, runner=None):
    binary = directory / f"out{opt}"
    if not binary.is_file():
        return {"outcome": "missing-binary", "hash": None}
    command = [runner or binary, binary] if runner else [binary]
    process = run(command, directory, timeout_ms)
    cell = {"run": process, "hash": None}
    if process["status"] == "timeout":
        cell["outcome"] = "timeout"
    elif process["status"] == "signal":
        cell["outcome"] = "run-crash"
    elif process["status"] == "failure":
        cell["outcome"] = "run-failure"
    else:
        value, error = parse_hash(process["stdout"])
        cell["hash"] = value
        if error is not None:
            cell["outcome"] = error
        elif process["stderr"]:
            cell["outcome"] = "unexpected-stderr"
        else:
            cell["outcome"] = "success"
    return cell


def campaign_seed(yarpgen, clangxx, seed, root, max_dims, timeout_ms):
    record = {"seed": seed, "cells": []}
    generated = generate(yarpgen, seed, root, max_dims, timeout_ms)
    record["generation"] = generated
    if generated["status"] != "complete":
        record["outcome"] = "generation-failure"
        return record
    hashes = {}
    for opt in OPT_LEVELS:
        compiled = compile_cell(clangxx, root / f"seed-{seed:04d}", opt, timeout_ms)
        executed = {"outcome": "not-run", "hash": None}
        if "binary" in compiled:
            executed = execute_cell(root / f"seed-{seed:04d}", opt, timeout_ms)
        compiled["run"] = executed
        record["cells"].append(compiled)
        if executed.get("hash") is not None and executed.get("outcome") == "success":
            hashes[opt] = executed["hash"]
    outcomes = [cell.get("outcome") for cell in record["cells"]]
    if any(outcome == "compiler-crash" for outcome in outcomes):
        record["outcome"] = "compiler-crash"
    elif any(outcome == "compile-failure" for outcome in outcomes):
        record["outcome"] = "compile-failure"
    elif any(outcome in ("timeout", "run-crash", "run-failure", "missing-binary") for outcome in outcomes):
        record["outcome"] = "run-failure"
    elif any(outcome in ("output-line-count", "output-format", "output-range", "unexpected-stderr") for outcome in outcomes):
        record["outcome"] = "malformed-output"
    elif len(hashes) != len(OPT_LEVELS):
        record["outcome"] = "incomplete"
    elif len(set(hashes.values())) == 1:
        record["outcome"] = "agreement"
        record["hash"] = next(iter(hashes.values()))
    else:
        record["outcome"] = "discrepancy"
    return record


def controls(clangxx, seed_root, timeout_ms):
    results = {}
    directory = (seed_root / "seed-0001").resolve()
    o0 = execute_cell(directory, "-O0", timeout_ms)
    if o0.get("hash") is None:
        results["runner-fault"] = {"expected": "discrepancy", "observed": "unavailable", "match": False}
    else:
        script = directory / "fault-run.py"
        script.write_text(
            "#!/usr/bin/env python3\n"
            "import subprocess, sys\n"
            "value = int(subprocess.check_output([sys.argv[1]], text=True).strip())\n"
            "print(value ^ 1)\n"
        )
        script.chmod(0o755)
        faulted = execute_cell(directory, "-O2", timeout_ms, runner=script)
        observed = "discrepancy" if faulted.get("hash") not in (None, o0["hash"]) else "agreement"
        results["runner-fault"] = {
            "expected": "discrepancy",
            "observed": observed,
            "match": observed == "discrepancy",
        }
    crash = (directory.parent / "crash-clang.sh").resolve()
    crash.write_text("#!/bin/sh\necho 'injected compiler crash' >&2\nkill -SEGV $$\n")
    crash.chmod(0o755)
    compiled = compile_cell(clangxx, directory, "-O2", timeout_ms, compiler=crash)
    results["compiler-crash"] = {
        "expected": "compiler-crash",
        "observed": compiled.get("outcome", "unexpected-success"),
        "match": compiled.get("outcome") == "compiler-crash",
    }
    return results


def identity_check(receipt, current):
    problems = []
    if receipt["generator"]["revision"] != current["generator"]["revision"]:
        problems.append("generator-revision")
    if receipt["generator"]["sha256"] != current["generator"]["sha256"]:
        problems.append("generator-binary")
    if receipt["compiler"]["sha256"] != current["compiler"]["sha256"]:
        problems.append("compiler-binary")
    if receipt["compiler"]["target"] != current["compiler"]["target"]:
        problems.append("compiler-target")
    if receipt["profile"]["flags"] != list(FLAGS):
        problems.append("flags")
    if receipt["profile"]["opt_levels"] != list(OPT_LEVELS):
        problems.append("opt-levels")
    return problems


def replay(receipt_path, clangxx, timeout_ms):
    receipt_path = receipt_path.resolve()
    receipt = json.loads(receipt_path.read_text())
    root = receipt_path.parent
    problems = []
    compiler = Path(clangxx).resolve() if clangxx else Path(receipt["compiler"]["path"]).resolve()
    actual = compiler_identity(compiler)
    if actual["sha256"] != receipt["compiler"]["sha256"]:
        problems.append("compiler-binary")
    if actual["target"] != receipt["compiler"]["target"]:
        problems.append("compiler-target")
    for seed in receipt["seeds"]:
        directory = root / seed["generation"]["directory"]
        for name, record in seed["generation"]["files"].items():
            path = directory / name
            if not path.is_file() or digest(path.read_bytes()) != record["sha256"]:
                problems.append(f"stale-source: {seed['seed']} {name}")
        for cell in seed["cells"]:
            compiled = compile_cell(compiler, directory, cell["opt"], timeout_ms)
            if "binary" not in compiled:
                problems.append(f"compile: {seed['seed']} {cell['opt']}")
                continue
            executed = execute_cell(directory, cell["opt"], timeout_ms)
            if executed.get("hash") != cell["run"].get("hash"):
                problems.append(f"hash: {seed['seed']} {cell['opt']}")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--yarpgen", type=Path)
    parser.add_argument("--clangxx", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--expect", type=Path)
    parser.add_argument("--seeds", default="1,2,3,4,5,6,7,8")
    parser.add_argument("--max-array-dims", type=int, default=1)
    parser.add_argument("--timeout-ms", type=int, default=120000)
    args = parser.parse_args()
    if args.replay is not None:
        problems = replay(args.replay, args.clangxx, args.timeout_ms)
        for problem in problems:
            print(problem)
        return 1 if problems else 0
    if args.out is None:
        raise SystemExit("--out is needed for a campaign")
    if args.yarpgen is None:
        raise SystemExit("--yarpgen is needed for a campaign")
    clangxx = args.clangxx or Path("clang++")
    yarpgen = args.yarpgen.resolve()
    if args.clangxx is None:
        located = shutil.which("clang++")
        if located is None:
            raise SystemExit("clang++ is absent")
        clangxx = Path(located)
    clangxx = Path(clangxx).resolve()
    seeds = [int(item) for item in args.seeds.split(",")]
    current = identity(yarpgen, clangxx)
    expected_identity = None
    if args.expect is not None:
        expected = json.loads(args.expect.read_text())
        problems = identity_check(expected, current)
        profile = expected.get("profile", {})
        if profile.get("max_array_dims") != args.max_array_dims:
            problems.append("max-array-dims")
        if profile.get("seeds") != seeds:
            problems.append("seeds")
        expected_identity = {"path": str(args.expect), "match": not problems, "problems": problems}
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    records = []
    for seed in seeds:
        record = campaign_seed(yarpgen, clangxx, seed, args.out, args.max_array_dims, args.timeout_ms)
        record["generation"]["directory"] = f"seed-{seed:04d}"
        records.append(record)
    check = controls(clangxx, args.out, args.timeout_ms)
    summary = {"agreement": 0, "discrepancy": 0, "failure": 0, "unsupported": []}
    for record in records:
        if record["outcome"] == "agreement":
            summary["agreement"] += 1
        elif record["outcome"] == "discrepancy":
            summary["discrepancy"] += 1
        else:
            summary["failure"] += 1
    receipt = {
        "schema": 1,
        "issue": 244,
        "generator": current["generator"],
        "compiler": current["compiler"],
        "host": current["host"],
        "profile": {
            "flags": list(FLAGS),
            "opt_levels": list(OPT_LEVELS),
            "max_array_dims": args.max_array_dims,
            "seeds": seeds,
            "reason": "The host cannot link the default array profile.",
        },
        "expected_identity": expected_identity,
        "seeds": records,
        "summary": summary,
        "controls": check,
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "limitations": LIMITATIONS,
    }
    receipt_path = args.out / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    replay_status = subprocess.run(
        [sys.executable, str(Path(__file__).resolve()), "--replay", str(receipt_path), "--clangxx", str(clangxx)],
        capture_output=True,
        text=True,
    ).returncode
    receipt["controls"]["replay"] = {"expected": 0, "observed": replay_status, "match": replay_status == 0}
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    passed = all(item["match"] for item in check.values())
    print(
        f"seeds={len(records)} agreement={summary['agreement']} "
        f"discrepancy={summary['discrepancy']} failure={summary['failure']} "
        f"controls={'pass' if passed else 'fail'} replay={replay_status}"
    )
    return 0 if passed and replay_status == 0 else 1


if __name__ == "__main__":
    sys.exit(main())

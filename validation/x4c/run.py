#!/usr/bin/env python3
"""Run the pinned x4c shift cohort with one model mutant.

The lane is opt-in. It reports unavailable when the pinned tree or tool is absent.
"""

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
PIN = "89b725ca3d534089675ef59f1606882218b6a3c8"
TREE = ROOT / ".tools/x4c/src"
TOOL = ROOT / ".tools/x4c/bin/x4c"
PORTS = [1, 2]
WIDTH = 128


def unavailable(reason):
    receipt = {"outcome": "unavailable", "detail": reason}
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def head():
    run = subprocess.run(
        ["git", "-C", str(TREE), "rev-parse", "HEAD"],
        capture_output=True, text=True, check=False,
    )
    return run.stdout.strip()


def run_tests(tree, filter_expression):
    started = time.monotonic()
    run = subprocess.run(
        ["cargo", "test", "--release", "-p", "tests", filter_expression],
        cwd=tree, capture_output=True, text=True, timeout=1800,
    )
    return {
        "command": ["cargo", "test", "--release", "-p", "tests", filter_expression],
        "exit_code": run.returncode,
        "wall_s": round(time.monotonic() - started, 2),
        "tail": (run.stderr + run.stdout).strip().splitlines()[-3:],
    }


def main():
    if not TREE.is_dir():
        return unavailable("The pinned x4c tree is absent")
    if not TOOL.is_file():
        return unavailable("The x4c binary is absent")
    actual = head()
    if actual != PIN:
        return unavailable(f"The pinned commit changed: {actual}")
    digest = hashlib.sha256(TOOL.read_bytes()).hexdigest()
    expected = [[port, 1 << port, 1] for port in PORTS]
    sidecar = TREE / "target/debug/libsidecar_lite.dylib"
    prebuild = {"outcome": "present"}
    if not sidecar.is_file():
        started = time.monotonic()
        build = subprocess.run(
            ["cargo", "build"], cwd=TREE, capture_output=True, text=True, timeout=1800
        )
        prebuild = {
            "outcome": "pass" if build.returncode == 0 else "failed",
            "wall_s": round(time.monotonic() - started, 2),
        }
    cohort = run_tests(TREE, "shift")
    full = run_tests(TREE, "")
    full_passed = full["exit_code"] == 0 and "test result: ok" in "\n".join(full["tail"])
    passed = cohort["exit_code"] == 0 and "test result: ok" in "\n".join(cohort["tail"])
    mutated = {"outcome": "not_run"}
    with tempfile.TemporaryDirectory(prefix="x4c-mutant-") as scratch:
        copy = Path(scratch) / "src"
        shutil.copytree(TREE, copy, symlinks=True, ignore=shutil.ignore_patterns("target"))
        fixture = copy / "test/src/shift.rs"
        text = fixture.read_text()
        changed = text.replace(
            "ports.iter().map(|&port| (port, 1u128 << port, 1)).collect();",
            "ports.iter().map(|&port| (port, 1u128 << (port + 1), 1)).collect();",
        )
        if changed == text:
            mutated = {"outcome": "fixture_changed"}
        else:
            fixture.write_text(changed)
            control = run_tests(copy, "shift::shift_by_egress_port")
            rejected = control["exit_code"] != 0
            mutated = {
                "outcome": "rejected" if rejected else "accepted",
                "detail": "The wrong shift model must fail the pipeline comparison.",
                "run": control,
            }
    front = {"outcome": "not_run"}
    good = TREE / "p4/examples/expressions.p4"
    bad = TREE / "p4/examples/bad/lexer/constants.p4"
    if good.is_file() and bad.is_file():
        accepted = subprocess.run(
            [str(TOOL), "--check", str(good)], capture_output=True, text=True
        )
        rejected = subprocess.run(
            [str(TOOL), "--check", str(bad)], capture_output=True, text=True
        )
        front = {
            "outcome": "pass" if accepted.returncode == 0 and rejected.returncode != 0 else "failed",
            "accepted": {"exit_code": accepted.returncode, "input": "p4/examples/expressions.p4"},
            "rejected": {
                "exit_code": rejected.returncode,
                "input": "p4/examples/bad/lexer/constants.p4",
                "tail": rejected.stderr.strip().splitlines()[-2:],
            },
        }
    ok = (passed and mutated["outcome"] == "rejected"
          and front["outcome"] == "pass" and full_passed
          and prebuild["outcome"] != "failed")
    receipt = {
        "outcome": "pass" if ok else "failed",
        "pin": {"commit": actual, "tool_sha256": digest, "ports": PORTS, "width": WIDTH},
        "oracle": {
            "source": "Hand-derived from the shift.p4 bitmap table and the eager egress shift.",
            "expected": expected,
        },
        "prebuild": prebuild,
        "cohort": cohort,
        "full_suite": full,
        "mutant": mutated,
        "front_end": front,
        "limit": "The cohort exercises the pinned upstream tests. Passing does not imply full P4, P4 Runtime, or hardware forwarding.",
    }
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "mutant": mutated["outcome"]}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

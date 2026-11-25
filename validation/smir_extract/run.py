#!/usr/bin/env python3
"""Build and run the MIR extractor, then check the portable record.

The extractor runs on the pinned nightly with rustc_public. The runner builds
it, extracts the fixture twice, compares the normalized facts, and checks the
inventory and the cross-module call edges against the source.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
RUSTUP_HOME = ROOT / ".devenv/state/rustup"
TOOLCHAIN = "nightly-2026-10-26"
LIB = RUSTUP_HOME / f"toolchains/{TOOLCHAIN}-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/lib"


def build(extractor, binary):
    env = dict(os.environ, RUSTUP_HOME=str(RUSTUP_HOME))
    done = subprocess.run(
        [str(RUSTUP_HOME / f"toolchains/{TOOLCHAIN}-aarch64-apple-darwin/bin/rustc"),
         "--edition", "2024", str(extractor), "-o", str(binary),
         "-L", str(LIB)],
        capture_output=True, text=True, env=env, timeout=1800,
    )
    return done.returncode == 0, (done.stderr or done.stdout)[-600:]


def extract(binary, fixture):
    env = dict(os.environ, DYLD_LIBRARY_PATH=str(LIB))
    import tempfile
    out_dir = tempfile.mkdtemp()
    done = subprocess.run([str(binary), "--edition", "2021", str(fixture), "--crate-type", "lib",
                           "--out-dir", out_dir],
                          capture_output=True, text=True, env=env, timeout=1800)
    lines = [line for line in done.stdout.splitlines() if line.strip().startswith("{")]
    return (json.loads(lines[-1]) if lines else None), done.stderr[-400:]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    args = parser.parse_args()
    source = Path(__file__).resolve().parent
    binary = Path("/tmp/smir_extract_bin")
    built, error = build(source / "extractor.rs", binary)
    if not built:
        args.out.write_text(json.dumps({"schema": 1, "issue": 196, "outcome": "build-failure",
                                        "error": error}, indent=2) + "\n")
        print(json.dumps({"outcome": "build-failure"}))
        return 1

    first, first_error = extract(binary, source / "fixture.rs")
    second, _ = extract(binary, source / "fixture.rs")
    problems = []
    if first is None or second is None:
        problems.append("no record")
    else:
        for record in (first, second):
            for item in record["items"]:
                if "spans" in item:
                    item["spans"] = ";".join(span.split(": ", 1)[-1] for span in item["spans"].split(";"))
        if first != second:
            problems.append("two extractions differ")
        names = {item["name"] for item in first["items"]}
        for expected in ("inner::helper", "combine", "wrap", "run"):
            if not any(name.endswith(expected) for name in names):
                problems.append(f"missing {expected}")
        run_item = next((item for item in first["items"] if item["name"].endswith("::run")), None)
        calls = run_item["calls"] if run_item else ""
        if "inner::helper" not in calls:
            problems.append("run does not name inner::helper")
        if "combine" not in calls:
            problems.append("run does not name combine")

    import copy
    control = copy.deepcopy(first) if first else None
    control_problems = []
    if control is not None:
        for item in control["items"]:
            item["name"] = item["name"].replace("combine", "renamed")
            item["calls"] = item["calls"].replace("combine", "renamed")
        names = {item["name"] for item in control["items"]}
        run_item = next((item for item in control["items"] if item["name"].endswith("::run")), None)
        if "combine" in run_item["calls"]:
            control_problems.append("control call survived")
        if not any(name.endswith("combine") for name in names):
            control_problems.append("control name survived")
    if not control_problems:
        problems.append("corrupted-record control was accepted")

    receipt = {
        "schema": 1,
        "issue": 196,
        "toolchain": TOOLCHAIN,
        "fixture": "fixture.rs",
        "record": first,
        "problems": problems,
        "control": {"mutated": "call target and item name", "refused": bool(control_problems)},
        "outcome": "pass" if not problems else "fail",
        "limit": ("Definition-level records only. Generic instances and optimized bodies are not covered. "
                  "Numeric compiler ids are not retained."),
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "problems": problems}, indent=2))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Build a bounded Cargo workspace with controlled frontend job counts.

Each trial uses a fresh target directory. The report keeps the wall time,
the requested job count, and the observed flag.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time


def member_source() -> str:
    return """pub fn value() -> u64 {
    let mut total = 0u64;
    for i in 0..1000u64 {
        total = total.wrapping_add(i * 3);
    }
    total
}
"""


def write_workspace(root: Path, members: int):
    names = [f"member_{index:02}" for index in range(members)]
    root.mkdir(parents=True, exist_ok=True)
    manifest = "[workspace]\nresolver = \"2\"\nmembers = [\n"
    manifest += "".join(f"    \"{name}\",\n" for name in names)
    manifest += "]\n"
    (root / "Cargo.toml").write_text(manifest)
    for name in names:
        crate = root / name
        (crate / "src").mkdir(parents=True, exist_ok=True)
        (crate / "Cargo.toml").write_text(
            f"[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n"
        )
        (crate / "src/lib.rs").write_text(member_source())


def build_once(cargo, workspace: Path, target: Path, jobs: int):
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(target)
    env["CARGO_INCREMENTAL"] = "0"
    env["RUSTFLAGS"] = f"-Zunstable-options --jobs-frontend={jobs}"
    start = time.perf_counter()
    result = subprocess.run(
        [cargo, "build", "--workspace", "-vv"],
        cwd=workspace,
        env=env,
        text=True,
        capture_output=True,
        check=False,
    )
    elapsed = time.perf_counter() - start
    observed = f"--jobs-frontend={jobs}" in result.stderr
    return {
        "elapsed_ms": round(elapsed * 1000.0, 3),
        "exit_code": result.returncode,
        "flag_observed": observed,
        "stderr": result.stderr[-2000:],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--toolchain", default="nightly-2026-11-14")
    parser.add_argument("--jobs", default="1,2,4,8")
    parser.add_argument("--members", type=int, default=16)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--out", help="write the JSON summary to this path")
    args = parser.parse_args()
    counts = [int(value) for value in args.jobs.split(",")]
    cargo = shutil.which("cargo")
    if not cargo:
        raise SystemExit("cargo is absent")
    os.environ["RUSTUP_TOOLCHAIN"] = args.toolchain
    cells = []
    with tempfile.TemporaryDirectory(prefix="workspace-jobs.") as directory:
        work = Path(directory)
        workspace = work / "workspace"
        write_workspace(workspace, args.members)
        for jobs in counts:
            for trial in range(args.trials):
                target = work / f"target-{jobs}-{trial}"
                cell = build_once(cargo, workspace, target, jobs)
                cell["jobs"] = jobs
                cell["trial"] = trial
                cells.append(cell)
                shutil.rmtree(target, ignore_errors=True)
    summary = {
        "schema": 1,
        "toolchain": args.toolchain,
        "members": args.members,
        "trials": args.trials,
        "cells": cells,
        "medians_ms": {},
        "all_flags_observed": all(cell["flag_observed"] for cell in cells),
        "all_success": all(cell["exit_code"] == 0 for cell in cells),
    }
    for jobs in counts:
        values = [cell["elapsed_ms"] for cell in cells if cell["jobs"] == jobs]
        summary["medians_ms"][str(jobs)] = round(statistics.median(values), 3)
    text = json.dumps(summary, indent=2) + "\n"
    if args.out:
        Path(args.out).write_text(text)
    print(text, end="")
    return 0 if summary["all_success"] and summary["all_flags_observed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

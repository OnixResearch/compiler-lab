#!/usr/bin/env python3
"""Check the pinned Lean libraries against their recorded build manifest.

The check mode verifies the checkout revisions, lockfile digests, toolchain
digests, and recorded outcomes. The optional build mode runs ``lake build``
with the pinned toolchain when that toolchain is present.
"""

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
DEFAULT_MANIFEST = LANE / "manifest.json"
DEFAULT_CHECKOUTS = ROOT / ".tools/lean-libraries"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def head(checkout):
    run = subprocess.run(
        ["git", "-C", str(checkout), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    return run.stdout.strip()


def toolchain_name(lean):
    return lean.replace("/", "--").replace(":", "---")


def toolchain_dir(checkouts, library):
    return checkouts / "elan" / "toolchains" / toolchain_name(library["lean"])


def check_library(checkouts, library):
    checkout = checkouts / library["name"].lower()
    row = {
        "name": library["name"],
        "checkout": str(checkout),
        "revision": library["revision"],
        "target": library["target"],
        "lean": library["lean"],
        "outcome": "pass",
        "problems": [],
    }
    if not checkout.is_dir():
        row["outcome"] = "unavailable"
        row["problems"].append("The checkout is absent")
        return row
    actual = head(checkout)
    row["head"] = actual
    if actual != library["revision"]:
        row["outcome"] = "fail"
        row["problems"].append(f"The checkout revision is {actual}")
    for name, key in (
        ("lake-manifest.json", "lake_manifest_sha256"),
        ("lean-toolchain", "lean_toolchain_sha256"),
    ):
        path = checkout / name
        if not path.is_file():
            row["outcome"] = "fail"
            row["problems"].append(f"{name} is absent")
            continue
        actual = digest(path)
        row[key] = actual
        if actual != library[key]:
            row["outcome"] = "fail"
            row["problems"].append(f"The {name} digest differs")
    recorded = {
        "jobs": library.get("jobs"),
        "elapsed_ms": library.get("elapsed_ms"),
    }
    row["recorded"] = recorded
    if not recorded["jobs"] or not recorded["elapsed_ms"]:
        row["outcome"] = "fail"
        row["problems"].append("The recorded build cost is absent")
    return row


def build_library(checkouts, library, timeout_s):
    toolchain = toolchain_dir(checkouts, library)
    lake = toolchain / "bin" / "lake"
    row = {
        "name": library["name"],
        "toolchain": str(toolchain),
        "lake": str(lake),
        "status": "not-run",
    }
    if not lake.is_file():
        row["status"] = "unavailable"
        row["reason"] = "The pinned Lean toolchain is absent"
        return row
    environment = dict(os.environ)
    environment["ELAN_HOME"] = str(checkouts / "elan")
    environment["PATH"] = f"{toolchain / 'bin'}:{environment.get('PATH', '')}"
    started = time.monotonic()
    try:
        run = subprocess.run(
            [str(lake), "build", library["target"]],
            cwd=checkouts / library["name"].lower(),
            capture_output=True,
            text=True,
            timeout=timeout_s,
            env=environment,
        )
    except subprocess.TimeoutExpired:
        row["status"] = "timeout"
        row["timeout_s"] = timeout_s
        row["wall_s"] = round(time.monotonic() - started, 2)
        return row
    row["status"] = "pass" if run.returncode == 0 else "fail"
    row["exit_code"] = run.returncode
    row["wall_s"] = round(time.monotonic() - started, 2)
    output = (run.stdout + run.stderr).strip().splitlines()
    row["tail"] = output[-3:]
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--checkouts", type=Path, default=DEFAULT_CHECKOUTS)
    parser.add_argument("--build", action="store_true")
    parser.add_argument("--timeout-s", type=int, default=3600)
    parser.add_argument("--out", type=Path, default=LANE / "receipt.json")
    options = parser.parse_args()

    manifest_bytes = options.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest.get("schema") != 1:
        raise SystemExit("The Lean library manifest schema is not 1")
    if manifest.get("status") != "pass":
        raise SystemExit(f"The Lean library manifest status is {manifest.get('status')}")
    libraries = manifest.get("libraries") or []
    if not libraries:
        raise SystemExit("The Lean library manifest holds no libraries")

    checks = [check_library(options.checkouts, library) for library in libraries]
    builds = []
    if options.build:
        builds = [
            build_library(options.checkouts, library, options.timeout_s)
            for library in libraries
        ]
    else:
        builds = [
            {
                "name": library["name"],
                "status": "not-run",
                "reason": "The check mode does not build",
            }
            for library in libraries
        ]

    if any(row["outcome"] != "pass" for row in checks):
        outcome = "fail"
    elif options.build and any(row["status"] != "pass" for row in builds):
        outcome = "unavailable" if any(
            row["status"] == "unavailable" for row in builds
        ) else "fail"
    else:
        outcome = "pass"
    receipt = {
        "schema": 1,
        "issues": [273, 274],
        "outcome": outcome,
        "mode": "build" if options.build else "check",
        "manifest": str(options.manifest),
        "manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "checkouts": checks,
        "builds": builds,
        "notes": [
            "A passing build is not proof admission of any theorem.",
            "The two libraries do not share a Lean toolchain.",
            "The arms stay opt-in and out of default lanes.",
            "The check mode uses the recorded build costs.",
        ],
    }
    options.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": outcome, "mode": receipt["mode"]}))
    return 0 if outcome == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

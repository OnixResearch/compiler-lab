#!/usr/bin/env python3
"""Run the pinned ABI Cafe C ABI profile and retain its observations."""

import argparse
import copy
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from validation.abi_cafe.results import check_report

SCHEMA = "compiler-lab.abi-cafe-receipt/v1"
PROFILE_SCHEMA = "compiler-lab.abi-cafe-profile/v1"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def first_line(command):
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    output = result.stdout.strip() or result.stderr.strip()
    return output.splitlines()[0] if output else "unknown"


def write_receipt(path, receipt):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(receipt, indent=2) + "\n")


def abi_command(tool, kdl, manifest):
    return [
        str(tool), "--disable-builtin-tests", "--disable-builtin-rules",
        "--add-tests", str(kdl.parent), "-t", ",".join(manifest["tests"]),
        "-c", manifest["convention"], "-r", manifest["repr"],
        "-l", ",".join(manifest["toolchains"]), "-p", ",".join(manifest["pairs"]),
        "-g", manifest["generator"], "-w", manifest["writer"], "--output-format", "json",
    ]


def report_controls(report, manifest):
    controls = {}

    def copy_check():
        changed = copy.deepcopy(report)
        return changed, changed["tests"][0]["results"]["check"]

    def record(label, expected, changed):
        verdict = check_report(changed, manifest)
        controls[label] = {k: v for k, v in verdict.items() if k not in ("pairs", "derived_summary")}
        controls[label]["expected_status"] = expected

    changed, check = copy_check()
    check["subtest_checks"][0]["result"] = {"Err": "Labeled value error"}
    record("tampered_value", "value-error", changed)
    changed, check = copy_check()
    check["subtest_checks"].pop()
    record("missing_result", "incomplete", changed)
    changed, check = copy_check()
    check["subtest_names"][-1] = check["subtest_names"][0]
    record("duplicate_name", "incomplete", changed)
    changed = copy.deepcopy(report)
    for test in changed["tests"]:
        del test["results"]["check"]["subtest_checks"]
    record("absent_results", "incomplete", changed)
    changed = copy.deepcopy(report)
    changed["tests"][0]["results"]["ran_to"] = "build"
    del changed["tests"][0]["results"]["check"]
    record("build_only", "incomplete", changed)
    changed = copy.deepcopy(report)
    changed["tests"].pop()
    record("missing_pair", "incomplete", changed)
    changed = copy.deepcopy(report)
    changed["tests"][0]["key"]["options"]["convention"] = "Rust"
    record("out_of_profile", "out-of-profile", changed)
    changed = copy.deepcopy(report)
    changed["summary"]["num_skipped"] += 1
    record("changed_summary", "inconsistent-summary", changed)
    return controls


def value_fixture(root, lane, work):
    base = work / "negative"
    base.mkdir(parents=True, exist_ok=True)
    caller = lane / "negative" / "caller.c"
    callee = lane / "negative" / "callee.rs"
    commands = [
        ["cc", "-std=c11", "-O0", "-c", str(caller), "-o", str(base / "caller.o")],
        [
            "rustc",
            "--edition", "2021",
            "--crate-type", "staticlib",
            "-C", "opt-level=0",
            str(callee),
            "-o", str(base / "libcallee.a"),
        ],
        ["cc", str(base / "caller.o"), str(base / "libcallee.a"), "-o", str(base / "negative-value")],
    ]
    results = []
    for command in commands:
        result = subprocess.run(command, cwd=base, capture_output=True, text=True, check=False)
        results.append(
            {
                "command": command,
                "exit": result.returncode,
                "stderr": result.stderr.strip(),
            }
        )
        if result.returncode != 0:
            sys.exit(f"value control build failed: {command[0]}")
    run = subprocess.run([str(base / "negative-value")], cwd=base, capture_output=True, text=True, check=False)
    output = run.stdout.strip()
    observed = None
    if "observed=" in output:
        observed = int(output.split("observed=")[1].split()[0])
    if run.returncode != 5 or observed != 34:
        sys.exit(f"value control did not reproduce: exit {run.returncode}, {output}")
    artifacts = []
    for name in ("caller.o", "libcallee.a", "negative-value"):
        path = base / name
        artifacts.append(
            {
                "path": str(path.relative_to(root)),
                "sha256": digest(path),
                "size": path.stat().st_size,
            }
        )
    return {
        "sources": {
            str(caller.relative_to(root)): digest(caller),
            str(callee.relative_to(root)): digest(callee),
        },
        "commands": commands,
        "builds": results[:2],
        "link": results[2],
        "run": {"exit": run.returncode, "stdout": output, "expected": 33, "observed": observed},
        "detected": True,
        "replay": "python3 validation/abi_cafe/run.py --replay",
        "artifacts": artifacts,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--abi-cafe", default=".tools/abi-cafe/bin/abi-cafe")
    parser.add_argument("--out", default="validation/abi_cafe/receipt.json")
    parser.add_argument("--replay", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent.parent
    lane = Path(__file__).resolve().parent
    tool = Path(args.abi_cafe)
    if not tool.is_absolute():
        tool = root / tool
    manifest_path = lane / "profile.json"
    out = Path(args.out)
    if not out.is_absolute():
        out = root / out

    if not tool.is_file():
        sys.exit(f"missing ABI Cafe binary: {tool}")
    manifest = json.loads(manifest_path.read_text())
    if manifest.get("schema") != PROFILE_SCHEMA:
        sys.exit("unexpected profile schema")
    kdl = lane / manifest["interface"]
    if manifest.get("interface_sha256") != digest(kdl):
        sys.exit("interface hash mismatch")

    triple = ""
    for line in subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=False).stdout.splitlines():
        if line.startswith("host:"):
            triple = line.split(":", 1)[1].strip()
    if triple != manifest["target"]:
        sys.exit(f"target mismatch: {triple} != {manifest['target']}")

    work = root / "runs" / "abi-cafe" / manifest["target"]
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    if args.replay:
        value = value_fixture(root, lane, work)
        print(f"value control: expected {value['run']['expected']} observed {value['run']['observed']}")
        return

    command = abi_command(tool, kdl, manifest)
    run = subprocess.run(command, cwd=work, capture_output=True, text=True, check=False)
    raw = work / "abi-cafe.stdout"
    raw.write_text(run.stdout)
    run_record = {"exit": run.returncode, "stderr": run.stderr.strip().splitlines()[-4:],
                  "work": str(work.relative_to(root)), "report": str(raw.relative_to(root)),
                  "report_sha256": digest(raw)}
    try:
        report = json.loads(run.stdout)
        verdict = check_report(report, manifest)
    except json.JSONDecodeError as error:
        verdict = {"status": "incomplete", "detail": f"Invalid ABI Cafe JSON: {error}"}
    if verdict["status"] == "pass" and run.returncode != 0:
        verdict.update(status="tool-failure", detail=f"ABI Cafe exited with {run.returncode}")
    failure_record = {"schema": SCHEMA, "run": run_record, "manifest_sha256": digest(manifest_path)}
    if verdict["status"] != "pass":
        write_receipt(out, {**failure_record, "verdict": verdict})
        sys.exit(f"ABI Cafe refused the report: {verdict['status']}. See {out}")

    controls = report_controls(report, manifest)
    if any(control["status"] != control["expected_status"] for control in controls.values()):
        write_receipt(out, {**failure_record, "verdict": {"status": "control-failure"}, "report_controls": controls})
        sys.exit(f"ABI Cafe report control failed. See {out}")

    artifacts = []
    for directory in ("generated_impls", "temp"):
        base = work / "target" / directory
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if path.is_file():
                artifacts.append(
                    {
                        "path": str(path.relative_to(root)),
                        "sha256": digest(path),
                        "size": path.stat().st_size,
                    }
                )
    if not artifacts:
        sys.exit("no retained artifacts")
    suffixes = {Path(item["path"]).suffix for item in artifacts}
    if ".o" not in suffixes or ".a" not in suffixes:
        sys.exit("missing object or archive artifacts")
    if not any(os.access(root / item["path"], os.X_OK) for item in artifacts):
        sys.exit("missing executable artifacts")

    value = value_fixture(root, lane, work)

    receipt = {
        "schema": SCHEMA,
        "tool": {
            "path": str(tool.relative_to(root)),
            "version": manifest["tool"]["version"],
            "sha256": digest(tool),
        },
        "host": {
            "triple": triple,
            "cc": first_line(["cc", "--version"]),
            "rustc": first_line(["rustc", "-vV"]),
            "uname": platform.platform(),
        },
        "profile": {
            "manifest": str(manifest_path.relative_to(root)),
            "manifest_sha256": digest(manifest_path),
            "kdl": str(kdl.relative_to(root)),
            "kdl_sha256": digest(kdl),
            "command": command,
        },
        "run": run_record,
        "verdict": verdict,
        "report_controls": controls,
        "summary": report.get("summary"),
        "tests": [
            {
                "pair": f"{test['key']['caller']}_calls_{test['key']['callee']}",
                "key": test["key"],
                "conclusion": test.get("conclusion"),
                "ran_to": test["results"].get("ran_to"),
                "check": test["results"].get("check"),
                "source": test["results"].get("source"),
                "link": test["results"].get("link"),
            }
            for test in report.get("tests", [])
        ],
        "artifacts": artifacts,
        "negative_control": {
            **{name: "rejected" for name in controls},
            "value_fixture": "detected",
            "status": "pass",
        },
        "value_control": value,
        "limits": manifest["limits"],
    }
    write_receipt(out, receipt)
    print(
        f"ABI Cafe: {len(verdict['pairs'])} pairings, "
        f"{sum(map(len, verdict['pairs'].values()))} function results passed, "
        f"{len(artifacts)} artifacts, value control detected"
    )
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

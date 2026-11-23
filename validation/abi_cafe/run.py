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

SCHEMA = "compiler-lab.abi-cafe-receipt/v1"
PROFILE_SCHEMA = "compiler-lab.abi-cafe-profile/v1"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def first_line(command):
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    output = result.stdout.strip() or result.stderr.strip()
    return output.splitlines()[0] if output else "unknown"


def accepts(report, pairs, functions, manifest):
    summary = report.get("summary") or {}
    if summary.get("num_passed") != len(pairs):
        return False
    if summary.get("num_failed") or summary.get("num_busted"):
        return False
    conventions = {"c": "C"}
    reprs = {"c": "C"}
    generators = {"graffiti": "Graffiti"}
    writers = {"harness": "HarnessCallback"}
    seen = set()
    for test in report.get("tests") or []:
        key = test.get("key") or {}
        pair = f"{key.get('caller')}_calls_{key.get('callee')}"
        if pair not in pairs or pair in seen:
            return False
        options = key.get("options") or {}
        if options.get("convention") != conventions[manifest["convention"]]:
            return False
        if options.get("repr") != reprs[manifest["repr"]]:
            return False
        if options.get("val_generator") != generators[manifest["generator"]]:
            return False
        if options.get("val_writer") != writers[manifest["writer"]]:
            return False
        results = test.get("results") or {}
        if results.get("ran_to") != "check":
            return False
        check = results.get("check") or {}
        if check.get("all_passed") is not True:
            return False
        names = check.get("subtest_names") or []
        for function in functions:
            if not any(name.endswith("::" + function) for name in names):
                return False
        for subtest in check.get("subtest_checks") or []:
            if (subtest.get("result") or {}) != {"Ok": None}:
                return False
        seen.add(pair)
    return seen == set(pairs)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--abi-cafe", default=".tools/abi-cafe/bin/abi-cafe")
    parser.add_argument("--out", default="validation/abi_cafe/receipt.json")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent.parent
    lane = Path(__file__).resolve().parent
    tool = Path(args.abi_cafe)
    if not tool.is_absolute():
        tool = root / tool
    manifest_path = lane / "profile.json"
    kdl = lane / "tests" / "profile.kdl"
    out = Path(args.out)
    if not out.is_absolute():
        out = root / out

    if not tool.is_file():
        sys.exit(f"missing ABI Cafe binary: {tool}")
    manifest = json.loads(manifest_path.read_text())
    if manifest.get("schema") != PROFILE_SCHEMA:
        sys.exit("unexpected profile schema")

    triple = ""
    for line in subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=False).stdout.splitlines():
        if line.startswith("host:"):
            triple = line.split(":", 1)[1].strip()
    if triple != manifest["target"]:
        sys.exit(f"target mismatch: {triple} != {manifest['target']}")

    work = root / "runs" / "abi-cafe" / manifest["target"]
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)

    command = [
        str(tool),
        "--disable-builtin-tests",
        "--disable-builtin-rules",
        "--add-tests", str(kdl.parent),
        "-t", "profile",
        "-c", manifest["convention"],
        "-r", manifest["repr"],
        "-l", ",".join(manifest["toolchains"]),
        "-p", ",".join(manifest["pairs"]),
        "-g", manifest["generator"],
        "-w", manifest["writer"],
        "--output-format", "json",
    ]
    run = subprocess.run(command, cwd=work, capture_output=True, text=True, check=False)
    try:
        report = json.loads(run.stdout)
    except json.JSONDecodeError:
        sys.exit(f"ABI Cafe did not return JSON: {run.stdout[:400]} {run.stderr[:400]}")

    pairs = manifest["pairs"]
    functions = manifest["functions"]
    accepted = accepts(report, pairs, functions, manifest)

    tampered = copy.deepcopy(report)
    tampered["tests"][0]["results"]["check"]["subtest_checks"][0]["result"] = {
        "Err": {"value": "tampered"}
    }
    tampered_accepted = accepts(tampered, pairs, functions, manifest)

    build_only = copy.deepcopy(report)
    build_only["tests"][0]["results"]["ran_to"] = "build"
    build_only["tests"][0]["results"].pop("check", None)
    build_only_accepted = accepts(build_only, pairs, functions, manifest)

    missing = copy.deepcopy(report)
    missing["tests"] = missing["tests"][1:]
    missing["summary"]["num_passed"] = len(pairs) - 1
    missing_accepted = accepts(missing, pairs, functions, manifest)

    out_of_profile = copy.deepcopy(report)
    out_of_profile["tests"][0]["key"]["options"]["convention"] = "Rust"
    out_of_profile_accepted = accepts(out_of_profile, pairs, functions, manifest)

    if not accepted:
        sys.exit(f"ABI Cafe profile not accepted: exit {run.returncode}, {json.dumps(report.get('summary', {}))}")
    if tampered_accepted or build_only_accepted or missing_accepted or out_of_profile_accepted:
        sys.exit("negative control accepted")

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
        "run": {
            "exit": run.returncode,
            "stderr": run.stderr.strip().splitlines()[-4:],
            "work": str(work.relative_to(root)),
        },
        "summary": report.get("summary"),
        "tests": [
            {
                "pair": f"{test['key']['caller']}_calls_{test['key']['callee']}",
                "key": test["key"],
                "ran_to": test["results"].get("ran_to"),
                "check": test["results"].get("check"),
                "source": test["results"].get("source"),
                "link": test["results"].get("link"),
            }
            for test in report.get("tests", [])
        ],
        "artifacts": artifacts,
        "negative_control": {
            "tampered_value": "rejected" if not tampered_accepted else "accepted",
            "build_only": "rejected" if not build_only_accepted else "accepted",
            "missing_pair": "rejected" if not missing_accepted else "accepted",
            "out_of_profile": "rejected" if not out_of_profile_accepted else "accepted",
            "status": "pass",
        },
        "limits": manifest["limits"],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(
        f"ABI Cafe: {len(report['tests'])} pairings, {report['summary']['num_passed']} passed, "
        f"{len(artifacts)} artifacts, negative control rejected"
    )
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

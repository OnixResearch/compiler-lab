#!/usr/bin/env python3
"""Verify two pinned Dafny programs and record the controls."""

import argparse
import datetime as dt
import hashlib
import json
import re
import subprocess
import sys
import time
from pathlib import Path

ISSUE = 245
PROGRAMS = ("programs/array_find.dfy", "programs/graph_reach.dfy")
DRIVERS = (
    ("programs/driver.dfy", ["1", "-1", "-1"]),
    ("programs/driver_graph.dfy", ["true true true"]),
)
TRACES = ("programs/array_tests.dfy", "programs/graph_tests.dfy")
SUMMARY = re.compile(r"Dafny program verifier finished with (\d+) verified, (\d+) errors?")
AUDIT = re.compile(r"Dafny auditor completed with (\d+) findings")
RESOURCES = re.compile(r"The total consumed resources are (\d+)")
TASK = re.compile(r"^(.+?):\s+(\d+)$")
REPEATS = 3
VACUITY = {
    "programs/array_find.dfy": "vacuity/array_find_vacuity.dfy",
    "programs/graph_reach.dfy": "vacuity/graph_reach_vacuity.dfy",
}
LIMITATIONS = [
    "The Dafny audit reports assumptions and verify-false attributes.",
    "The vacuity probes are authored, not a general AST splitter.",
    "A token scan also flags an explicit ensures true.",
    "The graph fixture is a fixed three-node topology, not a general traversal.",
    "The trace tests check concrete postconditions, not loop invariants at every step.",
    "The complexity metric is experimental and does not identify every assertion batch.",
    "The NFV controls and external benchmark pairs are out of scope.",
    "A verified pilot is not a proof of the native backend or runtime.",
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
        return {"status": "timeout", "exit": None, "stdout": "", "stderr": ""}
    return {
        "status": "success" if proc.returncode == 0 else "failure",
        "exit": proc.returncode,
        "stdout": proc.stdout,
        "stderr": proc.stderr,
    }


def identity(dafny):
    if not Path(dafny).is_file():
        raise SystemExit(f"The Dafny executable is absent: {dafny}")
    version = run([dafny, "--version"], Path.cwd(), 30000)
    if version["exit"] != 0:
        raise SystemExit(f"Cannot read the Dafny version: {dafny}")
    return {
        "path": str(Path(dafny).resolve()),
        "version": version["stdout"].strip(),
        "sha256": digest(Path(dafny).read_bytes()),
    }


def cleaned(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"//[^\n]*", "", text)
    return re.sub(r'"(?:\\.|[^"\\])*"', '""', text)


def trace(dafny, path, root, timeout_ms):
    result = run([dafny, "test", str(path)], root, timeout_ms)
    text = result["stdout"] + result["stderr"]
    if result["status"] == "timeout":
        outcome = "timeout"
    elif result["exit"] == 0 and "PASSED" in text and "FAILED" not in text:
        outcome = "passed"
    elif result["exit"] != 0:
        outcome = "failed"
    else:
        outcome = "incomplete"
    return {
        "path": path,
        "sha256": digest((root / path).read_bytes()),
        "outcome": outcome,
        "stdout": result["stdout"],
        "stderr": result["stderr"],
        "exit": result["exit"],
        "status": result["status"],
    }


def audit(text):
    text = cleaned(text)
    findings = []
    if re.search(r"\bassume\b", text):
        findings.append("assume")
    if "{:axiom}" in text:
        findings.append("axiom")
    if re.search(r"\{:\s*verify\s+false\s*\}", text):
        findings.append("verify-false")
    if "{:extern}" in text:
        findings.append("extern")
    if re.search(r"^\s*ensures\s+true\s*$", text, re.M):
        findings.append("tautological-postcondition")
    return sorted(set(findings))


def tool_audit(dafny, path, root, timeout_ms):
    result = run([dafny, "audit", str(path)], root, timeout_ms)
    text = result["stdout"] + result["stderr"]
    match = AUDIT.search(text)
    return {
        "findings": int(match.group(1)) if match else None,
        "warnings": [line.strip() for line in text.splitlines() if "Warning:" in line],
        "exit": result["exit"],
        "status": result["status"],
        "stdout": result["stdout"],
        "stderr": result["stderr"],
    }


def probe(dafny, path, root, timeout_ms):
    result = run([dafny, "verify", str(path)], root, timeout_ms)
    match = SUMMARY.search(result["stdout"] + result["stderr"])
    outcome = "incomplete"
    if result["status"] == "timeout":
        outcome = "timeout"
    elif match is not None and int(match.group(2)) == 0 and result["exit"] == 0:
        outcome = "vacuous"
    elif match is not None:
        outcome = "not-vacuous"
    return {
        "path": path,
        "outcome": outcome,
        "verified": int(match.group(1)) if match else None,
        "errors": int(match.group(2)) if match else None,
        "exit": result["exit"],
        "status": result["status"],
        "stdout": result["stdout"],
        "stderr": result["stderr"],
    }


def complexity(dafny, path, root, timeout_ms):
    started = time.monotonic()
    result = run([dafny, "measure-complexity", str(path)], root, timeout_ms)
    elapsed = round((time.monotonic() - started) * 1000)
    text = result["stdout"] + result["stderr"]
    match = RESOURCES.search(text)
    tasks = []
    for line in text.splitlines():
        item = TASK.match(line.strip())
        if item is not None:
            tasks.append({"location": item.group(1), "resources": int(item.group(2))})
    outcome = "measured" if match else ("timeout" if result["status"] == "timeout" else "incomplete")
    return {
        "path": path,
        "outcome": outcome,
        "total_resources": int(match.group(1)) if match else None,
        "tasks": tasks,
        "elapsed_ms": elapsed,
        "exit": result["exit"],
        "status": result["status"],
        "stdout": result["stdout"],
        "stderr": result["stderr"],
    }


def verify(dafny, path, root, timeout_ms):
    source = (root / path).read_bytes()
    token = audit(source.decode("utf-8"))
    tool = tool_audit(dafny, path, root, timeout_ms)
    findings = list(token)
    if tool["findings"]:
        findings.append("tool-audit")
    record = {
        "path": path,
        "sha256": digest(source),
        "audit": {
            "token": token,
            "tool": tool,
            "findings": sorted(set(findings)),
        },
        "verify": {"outcome": "refused" if findings else "not-run"},
    }
    if findings:
        return record
    spec = VACUITY.get(path)
    if spec is not None:
        checked = probe(dafny, spec, root, timeout_ms)
        record["vacuity"] = checked
        if checked["outcome"] != "not-vacuous":
            findings.append(f"vacuity-{checked['outcome']}")
            record["audit"]["findings"] = sorted(set(findings))
            record["verify"] = {"outcome": "refused"}
            return record
    runs = []
    for _ in range(REPEATS):
        started = time.monotonic()
        result = run([dafny, "verify", "--progress", "Symbol", str(path)], root, timeout_ms)
        elapsed = round((time.monotonic() - started) * 1000)
        match = SUMMARY.search(result["stdout"] + result["stderr"])
        runs.append(
            {
                "exit": result["exit"],
                "status": result["status"],
                "verified": int(match.group(1)) if match else None,
                "errors": int(match.group(2)) if match else None,
                "elapsed_ms": elapsed,
                "stdout": result["stdout"],
                "stderr": result["stderr"],
            }
        )
    first = runs[0]
    samples = [item["elapsed_ms"] for item in runs]
    ordered = sorted(samples)
    stable = (
        len(
            {
                (item["status"], item["exit"], item["verified"], item["errors"])
                for item in runs
            }
        )
        == 1
    )
    record["verify"] = {
        "outcome": "incomplete",
        "exit": first["exit"],
        "status": first["status"],
        "verified": first["verified"],
        "errors": first["errors"],
        "samples_ms": samples,
        "min_ms": ordered[0],
        "median_ms": ordered[len(ordered) // 2],
        "max_ms": ordered[-1],
        "stable": stable,
        "stdout": first["stdout"],
        "stderr": first["stderr"],
    }
    if any(item["status"] == "timeout" for item in runs):
        record["verify"]["outcome"] = "timeout"
    elif not stable:
        record["verify"]["outcome"] = "unstable"
    elif first["verified"] is not None and first["errors"] == 0 and first["exit"] == 0:
        record["verify"]["outcome"] = "verified"
    elif first["verified"] is not None:
        record["verify"]["outcome"] = "failed"
    return record


def execute(dafny, path, expected, root, timeout_ms):
    result = run([dafny, "run", path], root, timeout_ms)
    lines = [
        line
        for line in result["stdout"].splitlines()
        if line.strip() and not line.startswith("Dafny program verifier finished")
    ]
    return {
        "path": path,
        "sha256": digest((root / path).read_bytes()),
        "expected": expected,
        "observed": lines,
        "outcome": "executed" if result["exit"] == 0 and lines == expected else "failed",
        "stdout": result["stdout"],
        "stderr": result["stderr"],
        "exit": result["exit"],
        "status": result["status"],
    }


def controls(dafny, root, out, timeout_ms):
    expected = {
        "failing_postcondition.dfy": "failed",
        "false_invariant.dfy": "failed",
        "off_by_one.dfy": "failed",
        "omitted_frame.dfy": "failed",
        "assume.dfy": "refused",
        "bodyless.dfy": "refused",
        "skipped_termination.dfy": "refused",
        "verify_false.dfy": "refused",
        "tautology.dfy": "refused",
    }
    results = {}
    for name, wanted in expected.items():
        record = verify(dafny, f"controls/{name}", root, timeout_ms)
        observed = record["verify"]["outcome"]
        results[name] = {
            "expected": wanted,
            "observed": observed,
            "match": observed == wanted,
        }
    fake = out / "controls" / "fake-dafny.sh"
    fake.parent.mkdir(parents=True, exist_ok=True)
    fake.write_text("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo fake; exit 0; fi\necho garbage\nexit 0\n")
    fake.chmod(0o755)
    malformed = verify(fake, "controls/failing_postcondition.dfy", root, timeout_ms)
    results["malformed-output"] = {
        "expected": "incomplete",
        "observed": malformed["verify"]["outcome"],
        "match": malformed["verify"]["outcome"] == "incomplete",
    }
    try:
        identity(root / "absent-dafny")
        missing = "available"
    except SystemExit:
        missing = "unavailable"
    results["missing-tool"] = {
        "expected": "unavailable",
        "observed": missing,
        "match": missing == "unavailable",
    }
    vacuity = probe(dafny, "vacuity/tautology_vacuity.dfy", root, timeout_ms)
    results["vacuity-tautology"] = {
        "expected": "vacuous",
        "observed": vacuity["outcome"],
        "match": vacuity["outcome"] == "vacuous",
    }
    failing = trace(dafny, "controls/failing_test.dfy", root, timeout_ms)
    results["trace-failure"] = {
        "expected": "failed",
        "observed": failing["outcome"],
        "match": failing["outcome"] == "failed",
    }
    results["status"] = "pass" if all(item["match"] for item in results.values()) else "fail"
    return results


def replay(receipt_path, dafny, timeout_ms):
    receipt_path = receipt_path.resolve()
    receipt = json.loads(receipt_path.read_text())
    root = receipt_path.parent
    problems = []
    tool = identity(dafny or receipt["tool"]["path"])
    if tool["sha256"] != receipt["tool"]["sha256"]:
        problems.append("tool-binary")
    if tool["version"] != receipt["tool"]["version"]:
        problems.append("tool-version")
    for path in PROGRAMS:
        source = (root / path).read_bytes()
        record = next((item for item in receipt["programs"] if item["path"] == path), None)
        if record is None or record["sha256"] != digest(source):
            problems.append(f"stale-source: {path}")
    for path, expected in DRIVERS:
        driver = (root / path).read_bytes()
        previous = next((item for item in receipt["execution"] if item["path"] == path), None)
        if previous is None or digest(driver) != previous["sha256"]:
            problems.append(f"stale-source: {path}")
    for path, expected in DRIVERS:
        execution = execute(tool["path"], path, expected, root, timeout_ms)
        previous = next(item for item in receipt["execution"] if item["path"] == path)
        if execution["outcome"] != previous["outcome"]:
            problems.append(f"execution: {path}")
    for path in TRACES:
        source = (root / path).read_bytes()
        previous = next((item for item in receipt["traces"] if item["path"] == path), None)
        if previous is None or digest(source) != previous["sha256"]:
            problems.append(f"stale-source: {path}")
    for path in TRACES:
        checked = trace(tool["path"], path, root, timeout_ms)
        previous = next(item for item in receipt["traces"] if item["path"] == path)
        if checked["outcome"] != previous["outcome"]:
            problems.append(f"trace: {path}")
    for path in PROGRAMS:
        record = verify(tool["path"], path, root, timeout_ms)
        previous = next(item for item in receipt["programs"] if item["path"] == path)
        if record["verify"]["outcome"] != previous["verify"]["outcome"]:
            problems.append(f"outcome: {path}")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dafny", type=Path)
    parser.add_argument("--out", type=Path, default=Path(__file__).parent)
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--timeout-ms", type=int, default=120000)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    if args.replay is not None:
        problems = replay(args.replay, args.dafny, args.timeout_ms)
        for problem in problems:
            print(problem)
        return 1 if problems else 0
    if args.dafny is None:
        raise SystemExit("--dafny is needed")
    tool = identity(args.dafny)
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    programs = [verify(tool["path"], path, root, args.timeout_ms) for path in PROGRAMS]
    for item in programs:
        item["complexity"] = complexity(tool["path"], item["path"], root, args.timeout_ms)
    executions = [
        execute(tool["path"], path, expected, root, args.timeout_ms)
        for path, expected in DRIVERS
    ]
    traces = [trace(tool["path"], path, root, args.timeout_ms) for path in TRACES]
    check = controls(tool["path"], root, args.out, args.timeout_ms)
    receipt = {
        "schema": 1,
        "issue": ISSUE,
        "tool": tool,
        "programs": programs,
        "execution": executions,
        "traces": traces,
        "controls": check,
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "limitations": LIMITATIONS,
    }
    receipt_path = args.out / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    replay_status = subprocess.run(
        [sys.executable, str(Path(__file__).resolve()), "--replay", str(receipt_path), "--dafny", tool["path"]],
        capture_output=True,
        text=True,
    ).returncode
    receipt["replay"] = {"expected": 0, "observed": replay_status, "match": replay_status == 0}
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    passed = (
        all(program["verify"]["outcome"] == "verified" for program in programs)
        and all(item["outcome"] == "executed" for item in executions)
        and all(item["outcome"] == "passed" for item in traces)
        and check["status"] == "pass"
        and replay_status == 0
    )
    print(
        f"programs={len(programs)} executions={','.join(item['outcome'] for item in executions)} "
        f"traces={','.join(item['outcome'] for item in traces)} "
        f"controls={check['status']} replay={replay_status}"
    )
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())

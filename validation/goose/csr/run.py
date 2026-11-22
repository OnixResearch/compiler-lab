#!/usr/bin/env python3
"""Run the bounded Goose CSR comparison and its controls.

The script compiles the retained C, Rust, and Goose sources.
It measures both graphs with paired trials.
It checks the wrong-output control and the checkfree controls.
"""

import argparse
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
VALID = "29700000000:12"
WRONG = "33000000000:12"
BAD_DIAGNOSTIC = "keeps a bounds check"
CRITERION = (
    "GO if every Goose trial is faster than every C and Rust trial on both graphs. "
    "NO-GO if every Goose trial is slower than every C and Rust trial on both. "
    "INCONCLUSIVE otherwise."
)


def run(command, cwd=None):
    return subprocess.run(
        command,
        cwd=cwd,
        text=True,
        capture_output=True,
        check=False,
    )


def first_two(stdout):
    parts = stdout.strip().split(":")
    if len(parts) < 2:
        return stdout.strip()
    return f"{parts[0]}:{parts[1]}"


def parse_ms(stdout):
    parts = stdout.strip().split(":")
    if len(parts) < 3:
        return None
    value = float(parts[2])
    return value / 1_000_000.0 if value > 10_000.0 else value


def compile_all(goose, goose_root, work):
    tools = {}
    commands = {
        "c": [
            "clang",
            "-O2",
            "-std=c11",
            str(ROOT / "csr_runtime.c"),
            "-o",
            str(work / "csr-c"),
        ],
        "rust": [
            "rustc",
            "-O",
            str(ROOT / "csr_runtime.rs"),
            "-o",
            str(work / "csr-rust"),
        ],
    }
    for name, command in commands.items():
        result = run(command)
        if result.returncode != 0:
            return None, f"{name} compile failed: {result.stderr.strip()}"
        tools[name] = work / f"csr-{name}"
    result = run(
        [
            str(goose),
            "build",
            str(ROOT / "csr_runtime.goose"),
            "-o",
            str(work / "csr-goose"),
        ],
        cwd=goose_root,
    )
    if result.returncode != 0:
        return None, f"Goose compile failed: {result.stderr.strip()}"
    tools["goose"] = work / "csr-goose"
    result = run(
        [
            str(goose),
            "build",
            str(ROOT / "csr_checked.goose"),
            "-o",
            str(work / "csr-checked"),
        ],
        cwd=goose_root,
    )
    if result.returncode != 0:
        return None, f"checked-index compile failed: {result.stderr.strip()}"
    tools["checked"] = work / "csr-checked"
    return tools, None


def measure(tools, inputs, trials):
    names = [name for name in tools if name != "checked"]
    outputs = {name: {} for name in names}
    times = {name: {label: [] for label in inputs} for name in names}
    for name in names:
        for path in inputs.values():
            run([str(tools[name]), str(path)])
    for _ in range(trials):
        for label, path in inputs.items():
            for name in names:
                result = run([str(tools[name]), str(path)])
                if result.returncode != 0:
                    return None, f"{name} {label} run failed"
                parts = result.stdout.strip().split(":")
                if len(parts) < 3:
                    return None, f"{name} {label} output lacks a time"
                outputs[name][label] = f"{parts[0]}:{parts[1]}"
                value = float(parts[2])
                times[name][label].append(value / 1_000_000.0 if value > 10_000.0 else value)
    medians = {
        name: {label: statistics.median(values) for label, values in by_label.items()}
        for name, by_label in times.items()
    }
    return {"outputs": outputs, "times_ms": times, "medians_ms": medians}, None


def decide(times):
    labels = ("valid", "wrong")
    verdicts = []
    ranges = {}
    for label in labels:
        goose = times["goose"][label]
        others = times["c"][label] + times["rust"][label]
        ranges[label] = {
            "goose_min": min(goose),
            "goose_max": max(goose),
            "other_min": min(others),
            "other_max": max(others),
        }
        if max(goose) < min(others):
            verdicts.append("faster")
        elif min(goose) > max(others):
            verdicts.append("slower")
        else:
            verdicts.append("overlap")
    if all(verdict == "faster" for verdict in verdicts):
        decision = "GO"
    elif all(verdict == "slower" for verdict in verdicts):
        decision = "NO-GO"
    else:
        decision = "INCONCLUSIVE"
    ratios = {}
    for label in labels:
        goose_median = statistics.median(times["goose"][label])
        best = min(
            statistics.median(times["c"][label]),
            statistics.median(times["rust"][label]),
        )
        ratios[label] = goose_median / best if best else None
    return decision, ratios, ranges


def checked_index(binary):
    valid = run([str(binary), str(ROOT / "csr_input.txt")])
    invalid = run([str(binary), str(ROOT / "csr_invalid.txt")])
    return {
        "valid_stdout": first_two(valid.stdout),
        "valid_exit_code": valid.returncode,
        "invalid_exit_code": invalid.returncode,
        "invalid_stdout": invalid.stdout.strip(),
        "invalid_stderr": invalid.stderr.strip(),
    }


def checkfree(goose, goose_root):
    good = run([str(goose), "check", str(ROOT / "checkfree_good.goose")], cwd=goose_root)
    bad = run([str(goose), "check", str(ROOT / "checkfree_bad.goose")], cwd=goose_root)
    return {
        "good_exit_code": good.returncode,
        "bad_exit_code": bad.returncode,
        "bad_diagnostic": BAD_DIAGNOSTIC in bad.stdout + bad.stderr,
        "bad_stderr": bad.stderr.strip(),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--goose", required=True, help="path to the built goose compiler")
    parser.add_argument("--goose-root", help="Goose source root for stdlib imports")
    parser.add_argument("--trials", type=int, default=5, help="paired timing trials")
    parser.add_argument("--out", help="write the JSON summary to this path")
    args = parser.parse_args()
    goose = Path(args.goose).resolve()
    goose_root = (
        Path(args.goose_root).resolve()
        if args.goose_root
        else goose.parent.parent.resolve()
    )
    failures = []
    with tempfile.TemporaryDirectory(prefix="goose-csr.") as directory:
        work = Path(directory)
        tools, error = compile_all(goose, goose_root, work)
        if error:
            failures.append(error)
            summary = {"status": "fail", "failures": failures}
        else:
            inputs = {"valid": ROOT / "csr_input.txt", "wrong": ROOT / "csr_wrong.txt"}
            measured, error = measure(tools, inputs, args.trials)
            if error:
                failures.append(error)
                summary = {"status": "fail", "failures": failures}
            else:
                outputs = measured["outputs"]
                for name in ("c", "rust", "goose"):
                    if outputs[name]["valid"] != VALID:
                        failures.append(f"{name} valid output {outputs[name]['valid']}")
                    if outputs[name]["wrong"] != WRONG:
                        failures.append(f"{name} wrong output {outputs[name]['wrong']}")
                    if outputs[name]["wrong"] == VALID:
                        failures.append(f"{name} wrong-output control matched the valid output")
                check = checkfree(goose, goose_root)
                if check["good_exit_code"] != 0:
                    failures.append("checkfree good kernel did not compile")
                if check["bad_exit_code"] == 0 or not check["bad_diagnostic"]:
                    failures.append("checkfree bad kernel did not trigger the diagnostic")
                checked = checked_index(tools["checked"])
                if checked["valid_stdout"] != "351" or checked["valid_exit_code"] != 0:
                    failures.append("checked-index kernel did not print 351")
                if checked["invalid_exit_code"] == 0 or "out of bounds" not in checked["invalid_stderr"]:
                    failures.append("invalid node index did not abort")
                decision, ratios, ranges = decide(measured["times_ms"])
                summary = {
                    "status": "pass" if not failures else "fail",
                    "expected_valid": VALID,
                    "expected_wrong": WRONG,
                    "outputs": outputs,
                    "times_ms": measured["times_ms"],
                    "medians_ms": measured["medians_ms"],
                    "ranges_ms": ranges,
                    "ratios": ratios,
                    "decision": decision,
                    "criterion": CRITERION,
                    "checked_index": checked,
                    "checkfree": check,
                    "failures": failures,
                }
    text = json.dumps(summary, indent=2) + "\n"
    if args.out:
        Path(args.out).write_text(text)
    print(text, end="")
    return 0 if summary["status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

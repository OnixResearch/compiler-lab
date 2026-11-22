#!/usr/bin/env python3
"""Run the bounded Goose CSR comparison and its controls.

The script compiles the retained C, Rust, and Goose sources.
It checks the valid input and a wrong-output control.
It checks the positive and negative checkfree kernels.
"""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
VALID = "29700000000:12"
WRONG = "33000000000:12"
BAD_DIAGNOSTIC = "keeps a bounds check"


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


def run_inputs(tools, inputs):
    results = {}
    for name, binary in tools.items():
        if name == "checked":
            continue
        results[name] = {}
        for label, path in inputs.items():
            result = run([str(binary), str(path)])
            results[name][label] = {
                "exit_code": result.returncode,
                "stdout": first_two(result.stdout),
                "stderr": result.stderr.strip(),
            }
    return results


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
            results = run_inputs(tools, inputs)
            for name in ("c", "rust", "goose"):
                if results[name]["valid"]["stdout"] != VALID:
                    failures.append(f"{name} valid output {results[name]['valid']['stdout']}")
                if results[name]["wrong"]["stdout"] != WRONG:
                    failures.append(f"{name} wrong output {results[name]['wrong']['stdout']}")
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
            summary = {
                "status": "pass" if not failures else "fail",
                "expected_valid": VALID,
                "expected_wrong": WRONG,
                "results": results,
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

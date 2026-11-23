#!/usr/bin/env python3
"""Run pinned wasm-smith modules and shrink a labeled fault."""

import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

SCHEMA = "compiler-lab.wasm-fuzz-receipt/v1"
ROOT = Path(__file__).resolve().parent.parent.parent
SEEDS = ["compiler-lab", "wasm-seed-1", "wasm-seed-2", "wasm-seed-3"]
PROFILE = [
    "--min-memories", "0", "--max-memories", "0",
    "--min-imports", "0", "--max-imports", "0",
    "--min-funcs", "2", "--max-funcs", "2",
    "--gc-enabled", "false", "--reference-types-enabled", "false",
    "--simd-enabled", "false", "--threads-enabled", "false",
    "--exceptions-enabled", "false", "--tail-call-enabled", "false",
    "--memory64-enabled", "false", "--bulk-memory-enabled", "false",
]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(command, timeout, cwd=None, stdin=None):
    try:
        return subprocess.run(
            command,
            cwd=cwd,
            input=stdin,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except FileNotFoundError as error:
        return subprocess.CompletedProcess(command, 127, "", str(error))


def invoke(wasmtime, compiler, module, export, args, timeout):
    result = run(
        [
            str(wasmtime),
            "run",
            "-C",
            f"compiler={compiler}",
            "--invoke",
            export,
            str(module),
            *[str(arg) for arg in args],
        ],
        timeout,
    )
    return {
        "exit": result.returncode,
        "stdout": result.stdout.strip(),
        "stderr": result.stderr.strip().splitlines()[-2:],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--wasm-tools", default="wasm-tools")
    parser.add_argument("--wasmtime", default="wasmtime")
    parser.add_argument("--out", default="validation/wasm_fuzz/receipt.json")
    parser.add_argument("--timeout", type=float, default=120)
    args = parser.parse_args()
    lane = Path(__file__).resolve().parent
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    work = ROOT / "runs" / "wasm-fuzz"
    work.mkdir(parents=True, exist_ok=True)
    exports = lane / "fixtures" / "exports.wat"

    cases = []
    for seed in SEEDS:
        module = work / f"{seed}.wasm"
        result = run(
            [
                args.wasm_tools,
                "smith",
                "--exports",
                str(exports),
                *PROFILE,
                "-o",
                str(module),
            ],
            args.timeout,
            stdin=seed,
        )
        if result.returncode != 0:
            cases.append({"seed": seed, "outcome": "generator-failure"})
            continue
        cranelift = invoke(args.wasmtime, "cranelift", module, "f", [3, 5], args.timeout)
        winch = invoke(args.wasmtime, "winch", module, "f", [3, 5], args.timeout)
        same_trap = (
            "unreachable" in " ".join(cranelift["stderr"])
            and "unreachable" in " ".join(winch["stderr"])
        )
        cases.append(
            {
                "seed": seed,
                "outcome": "completed",
                "module": str(module.relative_to(ROOT)),
                "module_sha256": digest(module),
                "cranelift": cranelift,
                "winch": winch,
                "same_trap": same_trap,
                "agreement": cranelift["exit"] == winch["exit"]
                and cranelift["stdout"] == winch["stdout"]
                and same_trap,
            }
        )

    fault_script = work / "fault.sh"
    fault_script.write_text(
        "#!/bin/sh\n"
        f'"{args.wasm_tools}" print "$1" 2>/dev/null | grep -q \'export "f"\' || exit 1\n'
        f'cranelift=$("{args.wasmtime}" run -C compiler=cranelift --invoke f "$1" 3 5 2>/dev/null)\n'
        f'winch=$("{args.wasmtime}" run -C compiler=winch --invoke f "$1" 3 5 2>/dev/null)\n'
        'altered=$((winch + 1))\n'
        '[ "$altered" != "$cranelift" ]\n'
    )
    fault_script.chmod(0o755)
    labeled = cases[0] if cases and cases[0]["outcome"] == "completed" else None
    fault = {"outcome": "unavailable"}
    if labeled is not None:
        original = ROOT / labeled["module"]
        shrunken = work / "shrunken.wasm"
        shrink = run(
            [args.wasm_tools, "shrink", str(fault_script), str(original), "-o", str(shrunken)],
            args.timeout,
        )
        fault = {
            "outcome": "shrunk" if shrink.returncode == 0 and shrunken.is_file() else "shrink-failure",
            "original": labeled["module"],
            "original_sha256": labeled["module_sha256"],
            "shrunken": str(shrunken.relative_to(ROOT)) if shrunken.is_file() else None,
            "shrunken_sha256": digest(shrunken) if shrunken.is_file() else None,
            "exit": shrink.returncode,
            "stderr": shrink.stderr.strip().splitlines()[-2:],
        }

    controls = {
        "malformed": "malformed"
        if run(
            [args.wasm_tools, "validate", str(work / "missing.wasm")], args.timeout
        ).returncode
        != 0
        else "accepted",
        "missing_engine": "unavailable"
        if run([str(work / "missing-wasmtime"), "--version"], args.timeout).returncode != 0
        else "accepted",
    }

    summary = {
        "cases": len(cases),
        "agreement": sum(1 for case in cases if case.get("agreement")),
        "fault": fault["outcome"],
        "controls": controls,
    }
    summary["status"] = (
        "pass"
        if all(case.get("outcome") == "completed" for case in cases)
        and all(case.get("agreement") for case in cases)
        and fault["outcome"] == "shrunk"
        and controls["malformed"] == "malformed"
        and controls["missing_engine"] == "unavailable"
        else "fail"
    )
    receipt = {
        "schema": SCHEMA,
        "exports": {"path": str(exports.relative_to(ROOT)), "sha256": digest(exports)},
        "profile": PROFILE,
        "cases": cases,
        "fault": fault,
        "controls": controls,
        "summary": summary,
        "limits": [
            "Cranelift and Winch share Wasmtime.",
            "The profile covers integer arguments to the f export only.",
            "A trap is normalized as the unreachable message.",
            "The faulty adapter is synthetic and labeled.",
        ],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"wasm-fuzz: {summary}")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

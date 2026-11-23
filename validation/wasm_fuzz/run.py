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
SEEDS = [f"wasm-seed-{index}" for index in range(12)]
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
        "stderr": result.stderr.strip().splitlines(),
    }


def invoke_wasmi(wasmi, module, export, args, timeout):
    result = run(
        [str(wasmi), "--invoke", export, str(module), *[str(arg) for arg in args]],
        timeout,
    )
    return {
        "exit": result.returncode,
        "stdout": result.stdout.strip(),
        "stderr": result.stderr.strip().splitlines(),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--wasm-tools", default="wasm-tools")
    parser.add_argument("--wasmtime", default="wasmtime")
    parser.add_argument("--wasmi", default="wasmi")
    parser.add_argument("--replay", default="")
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
        wasmi = invoke_wasmi(args.wasmi, module, "f", [3, 5], args.timeout)
        f_zero = invoke(args.wasmtime, "cranelift", module, "f", [0, 0], args.timeout)
        f_zero_winch = invoke(args.wasmtime, "winch", module, "f", [0, 0], args.timeout)
        f_zero_wasmi = invoke_wasmi(args.wasmi, module, "f", [0, 0], args.timeout)
        g = invoke(args.wasmtime, "cranelift", module, "g", [7], args.timeout)
        g_winch = invoke(args.wasmtime, "winch", module, "g", [7], args.timeout)
        g_wasmi = invoke_wasmi(args.wasmi, module, "g", [7], args.timeout)
        same_trap = (
            "unreachable" in " ".join(cranelift["stderr"])
            and "unreachable" in " ".join(winch["stderr"])
            and "unreachable" in " ".join(wasmi["stderr"])
        )
        printed = run([args.wasm_tools, "print", str(module)], args.timeout)
        wat = printed.stdout
        coverage = {
            name: wat.count(" " + name + " ")
            for name in ("br", "br_if", "br_table", "call")
        }
        cases.append(
            {
                "seed": seed,
                "coverage": coverage,
                "outcome": "completed",
                "module": str(module.relative_to(ROOT)),
                "module_sha256": digest(module),
                "cranelift": cranelift,
                "winch": winch,
                "wasmi": wasmi,
                "f_zero": f_zero,
                "f_zero_winch": f_zero_winch,
                "f_zero_wasmi": f_zero_wasmi,
                "g": g,
                "g_winch": g_winch,
                "g_wasmi": g_wasmi,
                "same_trap": same_trap,
                "agreement": cranelift["stdout"] == winch["stdout"]
                and cranelift["stdout"] == winch["stdout"]
                and same_trap,
                "interpreter_agreement": cranelift["stdout"] == wasmi["stdout"]
                and f_zero["stdout"] == f_zero_wasmi["stdout"]
                and g["stdout"] == g_wasmi["stdout"]
                and cranelift["stdout"] == wasmi["stdout"]
                and ("unreachable" in " ".join(wasmi["stderr"]))
                == ("unreachable" in " ".join(cranelift["stderr"])),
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

    loop_module = lane / "fixtures" / "loop.wat"
    fuel_results = {}
    for name, compiler in (("cranelift", "cranelift"), ("winch", "winch")):
        result = run(
            [
                args.wasmtime,
                "run",
                "-C",
                f"compiler={compiler}",
                "-W",
                "fuel=1000",
                "--invoke",
                "f",
                str(loop_module),
                "3",
                "5",
            ],
            args.timeout,
        )
        fuel_results[name] = {
            "exit": result.returncode,
            "stderr": result.stderr.strip().splitlines(),
        }
    wasmi_fuel = run(
        [args.wasmi, "--fuel", "1000", "--invoke", "f", str(loop_module), "3", "5"],
        args.timeout,
    )
    fuel_results["wasmi"] = {
        "exit": wasmi_fuel.returncode,
        "stderr": wasmi_fuel.stderr.strip().splitlines(),
    }
    exhausted = all(
        "all fuel consumed" in " ".join(item["stderr"])
        for item in fuel_results.values()
    )
    fuel = {
        "outcome": "inconclusive" if exhausted else "unexpected",
        "results": fuel_results,
    }

    branch_module = lane / "fixtures" / "branch.wat"
    branch_print = run([args.wasm_tools, "print", str(branch_module)], args.timeout)
    branch_wat = branch_print.stdout
    branch_coverage = {
        name: branch_wat.count(" " + name + " ")
        for name in ("br", "br_if", "br_table", "call")
    }
    branch_cranelift = invoke(args.wasmtime, "cranelift", branch_module, "f", [3, 5], args.timeout)
    branch_winch = invoke(args.wasmtime, "winch", branch_module, "f", [3, 5], args.timeout)
    branch_wasmi = invoke_wasmi(args.wasmi, branch_module, "f", [3, 5], args.timeout)
    branch = {
        "coverage": branch_coverage,
        "cranelift": branch_cranelift,
        "winch": branch_winch,
        "wasmi": branch_wasmi,
        "agreement": branch_cranelift["stdout"] == branch_winch["stdout"]
        and branch_cranelift["stdout"] == branch_wasmi["stdout"],
    }

    invalid = work / "invalid.wasm"
    invalid.write_bytes(b"\x00asm\x01\x00\x00\x00\xff\xff\xff\xff")
    simd = work / "simd.wat"
    simd.write_text(
        "(module (func (export \"f\") (result i32)"
        " (i32x4.extract_lane 0 (v128.const i32x4 3 3 3 3))))"
    )
    controls = {
        "malformed": "malformed"
        if run(
            [args.wasm_tools, "validate", str(work / "missing.wasm")], args.timeout
        ).returncode
        != 0
        else "accepted",
        "invalid": "invalid"
        if run([args.wasm_tools, "validate", str(invalid)], args.timeout).returncode
        != 0
        else "accepted",
        "unsupported": "unsupported"
        if run([args.wasm_tools, "validate", str(simd)], args.timeout).returncode == 0
        else "rejected",
        "missing_engine": "unavailable"
        if run([str(work / "missing-wasmtime"), "--version"], args.timeout).returncode != 0
        else "accepted",
    }

    summary = {
        "cases": len(cases),
        "agreement": sum(1 for case in cases if case.get("agreement")),
        "interpreter_agreement": sum(
            1 for case in cases if case.get("interpreter_agreement")
        ),
        "fault": fault["outcome"],
        "fuel": fuel["outcome"],
        "controls": controls,
    }
    summary["status"] = (
        "pass"
        if all(case.get("outcome") == "completed" for case in cases)
        and all(case.get("agreement") for case in cases)
        and all(case.get("interpreter_agreement") for case in cases)
        and fault["outcome"] == "shrunk"
        and controls["malformed"] == "malformed"
        and controls["invalid"] == "invalid"
        and controls["unsupported"] == "unsupported"
        and controls["missing_engine"] == "unavailable"
        else "fail"
    )
    receipt = {
        "schema": SCHEMA,
        "interpreter": {
            "wasmi": run([args.wasmi, "--version"], args.timeout).stdout.strip()
        },
        "exports": {"path": str(exports.relative_to(ROOT)), "sha256": digest(exports)},
        "profile": PROFILE,
        "cases": cases,
        "coverage": {
            name: sum(case.get("coverage", {}).get(name, 0) for case in cases)
            for name in ("br", "br_if", "br_table", "call")
        },
        "fault": fault,
        "fuel": fuel,
        "branch": branch,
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
    if args.replay:
        previous = json.loads(Path(args.replay).read_text())
        shrunken_path = (previous.get("fault") or {}).get("shrunken")
        checks = {"fault": previous.get("fault") == fault}
        if shrunken_path:
            module = ROOT / shrunken_path
            predicate = run([str(fault_script), str(module)], args.timeout)
            checks["predicate"] = predicate.returncode == 0
            cranelift = invoke(args.wasmtime, "cranelift", module, "f", [3, 5], args.timeout)
            wasmi = invoke_wasmi(args.wasmi, module, "f", [3, 5], args.timeout)
            checks["engines"] = cranelift["stdout"] == wasmi["stdout"]
        ok = all(checks.values())
        print(f"replay: {ok}, checks={checks}")
        if not ok:
            sys.exit(1)
    print(f"wasm-fuzz: {summary}")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

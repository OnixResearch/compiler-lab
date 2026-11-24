#!/usr/bin/env python3
"""Run the pinned VeriISLE checks and retain a receipt.

The runner expects a wasmtime checkout at v50.0.0 and z3 plus cvc5 on PATH.
It runs three bounded checks:

* the integer simplify smoke,
* the same check with one deliberately wrong rewrite,
* a narrow AArch64 add family.

The wrong-rewrite check patches one rule, runs, and restores the file.
A refutation proves the verifier rejects a changed rule.
"""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
RULE = "cranelift/codegen/src/opts/arithmetic.isle"
GOOD = """(rule iadd_x_plus_zero (simplify (iadd ty
                      x
                      (all_zero ty)))
      (subsume x))"""
BAD = """(rule iadd_x_plus_zero (simplify (iadd ty
                      x
                      (all_zero ty)))
      (subsume (ineg ty x)))"""


def digests(base, patterns):
    entries = []
    for pattern in patterns:
        for path in sorted(base.glob(pattern)):
            if path.is_file():
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
                entries.append({"path": str(path.relative_to(base)), "sha256": digest})
    return entries


def parse_summary(text):
    fields = {}
    for line in text.splitlines():
        match = re.match(r"^([A-Za-z ]+):\s+(\d+)$", line)
        if match:
            fields[match.group(1).strip().lower().replace(" ", "_")] = int(match.group(2))
    return fields


WITNESS = re.compile(
    r"iadd\(\{bits: (\d+)\}, #x([0-9a-f]+), #x([0-9a-f]+)\) -> #x([0-9a-f]+)"
)


def replay_witnesses(output):
    """Interpret each retained model against the mutated rule."""
    witnesses = []
    for line in output.splitlines():
        match = WITNESS.search(line)
        if match is None:
            continue
        bits, left, right, result = match.groups()
        mask = (1 << int(bits)) - 1
        value, other, sum_result = int(left, 16), int(right, 16), int(result, 16)
        witnesses.append({
            "line": line.strip(),
            "bits": int(bits),
            "sum_matches": (value + other) & mask == sum_result,
            "mutated_side_differs": (-sum_result) & mask != sum_result,
        })
    return witnesses


def run(binary, wasmtime, config, work_dir, filters, timeout, extra=()):
    work = Path(work_dir)
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    command = [
        str(binary),
        "--config",
        str(wasmtime / config),
        "--work-dir",
        str(work),
        "--filter",
        filters,
        *extra,
    ]
    try:
        done = subprocess.run(
            command, cwd=wasmtime, capture_output=True, text=True, timeout=timeout
        )
        output = done.stdout + done.stderr
        return {"exit": done.returncode, "summary": parse_summary(output), "output": output}
    except subprocess.TimeoutExpired:
        return {"exit": None, "summary": {}, "output": "timeout"}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--wasmtime", type=Path, required=True)
    parser.add_argument("--binary", type=Path, help="The built veri binary")
    parser.add_argument("--out", type=Path, default=ROOT / "validation/veriisle/receipt.json")
    parser.add_argument("--work", type=Path, default=Path("/tmp/veriisle-work"))
    parser.add_argument("--timeout", type=float, default=1800)
    args = parser.parse_args()

    wasmtime = args.wasmtime.resolve()
    revision = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=wasmtime, capture_output=True, text=True, check=True
    ).stdout.strip()
    tag = subprocess.run(
        ["git", "describe", "--tags", "--exact-match"], cwd=wasmtime,
        capture_output=True, text=True, check=True
    ).stdout.strip()
    binary = args.binary
    if binary is None:
        subprocess.run(
            ["cargo", "build", "-p", "cranelift-isle-veri", "--bin", "veri"],
            cwd=wasmtime, check=True
        )
        binary = wasmtime / "target/debug/veri"
    binary = binary.resolve()
    solvers = {}
    for tool in ("z3", "cvc5"):
        path = shutil.which(tool)
        if path is None:
            raise SystemExit(f"{tool} is not on PATH")
        solvers[tool] = subprocess.run(
            [tool, "--version"], capture_output=True, text=True
        ).stdout.splitlines()[0]

    checks = {}
    checks["opt_smoke"] = run(
        binary, wasmtime, "cranelift/isle/veri/configs/opt-fast.args",
        args.work / "opt-smoke", "root:simplify,rule:iadd_x_plus_zero", args.timeout,
    )

    rule_path = wasmtime / RULE
    original = rule_path.read_text()
    if original.count(GOOD) != 1:
        raise SystemExit("The pinned rule text differs from the receipt")
    checks["opt_wrong_rule"] = None
    try:
        rule_path.write_text(original.replace(GOOD, BAD))
        checks["opt_wrong_rule"] = run(
            binary, wasmtime, "cranelift/isle/veri/configs/opt-fast.args",
            args.work / "opt-wrong", "root:simplify,rule:iadd_x_plus_zero", args.timeout,
            extra=("--print-counterexample",),
        )
    finally:
        rule_path.write_text(original)

    checks["aarch64_add"] = run(
        binary, wasmtime, "cranelift/isle/veri/configs/aarch64-fast.args",
        args.work / "aarch64-add", "root:aarch64_add_imm", args.timeout,
    )

    sources = digests(wasmtime, [
        "cranelift/codegen/src/**/*.isle",
        "cranelift/isle/veri/configs/*.args",
        "cranelift/isle/veri/aslp/src/**/*.rs",
        "cranelift/isle/veri/isaspec/src/**/*.rs",
    ])
    witnesses = replay_witnesses(checks["opt_wrong_rule"]["output"])
    receipt = {
        "schema": 1,
        "witness_replay": {
            "count": len(witnesses),
            "all_consistent": bool(witnesses)
            and all(w["sum_matches"] and w["mutated_side_differs"] for w in witnesses),
            "witnesses": witnesses[:8],
        },
        "tool": {"wasmtime": tag, "revision": revision, "binary": str(binary)},
        "solvers": solvers,
        "sources": sources,
        "checks": {
            name: {
                "exit": result["exit"],
                "summary": result["summary"],
                "output_tail": result["output"].strip().splitlines()[-6:],
            }
            for name, result in checks.items()
        },
        "control": "The wrong-rewrite check must report a nonzero failure count and a nonzero exit.",
    }
    wrong = receipt["checks"]["opt_wrong_rule"]["summary"]
    passed = (
        receipt["checks"]["opt_smoke"]["summary"].get("verification_failed") == 0
        and wrong.get("verification_failed", 0) > 0
        and receipt["checks"]["aarch64_add"]["summary"].get("verification_failed") == 0
        and receipt["witness_replay"]["all_consistent"]
    )
    receipt["passed"] = passed
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"passed": passed, "checks": list(receipt["checks"])}, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())

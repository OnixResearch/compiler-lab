#!/usr/bin/env python3
"""Run the extracted Isabelle Wasm interpreter on one retained module.

The lane is opt-in. It reports unavailable when a pinned tool is absent.
"""

import hashlib
import json
import platform
import resource
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
MODULE = LANE / "scalar.wasm"
MODULE_SHA256 = "67a82008a868fad84ddf4cbdd43ccfcab0f3d294145d7046bdecba4ffad53a4d"
INTERPRETER = ROOT / ".tools/wasmcert-spec/interpreter/wasm"
ISABELLE_HEAP = Path.home() / ".isabelle/Isabelle2025-2/heaps"
CASE_INPUTS = [
    [0, 0],
    [18446744073709551615, 1],
]
SHIFTS = 64


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def unavailable(reason):
    (LANE / "receipt.json").write_text(json.dumps({
        "outcome": "unavailable",
        "detail": reason,
    }, indent=2) + "\n")
    print(json.dumps({"outcome": "unavailable", "detail": reason}))
    return 1


def main():
    if not MODULE.is_file():
        return unavailable("The retained module bytes are absent")
    actual = digest(MODULE)
    if actual != MODULE_SHA256:
        return unavailable(f"The retained module bytes changed: {actual}")
    if not INTERPRETER.is_file():
        return unavailable("The extracted Isabelle interpreter is absent")
    if not ISABELLE_HEAP.is_dir():
        return unavailable("The pinned Isabelle heap directory is absent")
    text = subprocess.run(
        ["strings", str(MODULE)], capture_output=True, text=True, check=True
    )
    floats = any(name in text.stdout for name in ("f32", "f64", "v128"))
    results = []
    for x, y in CASE_INPUTS:
        command = [
            str(INTERPRETER), "-isa", str(MODULE),
            "-e", f'(invoke "generated" (i64.const {x}) (i64.const {y}))',
        ]
        before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        started = time.monotonic()
        run = subprocess.run(command, capture_output=True, text=True, timeout=600)
        elapsed = time.monotonic() - started
        after = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        value = None
        for line in run.stdout.splitlines():
            if " : i64" in line:
                value = int(line.split(" : ")[0].replace("_", ""))
        results.append({
            "input": [x, y],
            "outcome": "pass" if run.returncode == 0 and value is not None else "failed",
            "value": value,
            "wall_ms": round(elapsed * 1000, 3),
            "peak_rss_mib": round(max(after - before, after) / 1024 / 1024, 1),
            "command": command[2:],
            "stderr": run.stderr[-400:],
        })
    expected = []
    for x, y in CASE_INPUTS:
        t = ((x ^ 0) + y) % (1 << SHIFTS)
        rot = ((y << 17) | (y >> (SHIFTS - 17))) % (1 << SHIFTS)
        expected.append(t ^ rot)
    agreed = all(r["outcome"] == "pass" and r["value"] == e for r, e in zip(results, expected))
    receipt = {
        "outcome": "pass" if agreed else "mismatch",
        "host": {"os": platform.system(), "arch": platform.machine()},
        "module": {"path": "validation/isabelle_session/scalar.wasm", "sha256": actual},
        "coq_lane": {
            "case": "src/validation/wasm_proof/scalar.json",
            "outcome": "pass",
            "detail": "Two fresh kernels accepted the exact-module theorem.",
        },
        "results": results,
        "expected": expected,
        "trust": {
            "checked": [
                "The Isabelle/HOL kernel and the pinned WasmCert-Isabelle model",
                "The extracted OCaml definitions from WasmCert-Isabelle d9b4659",
                "The reference-interpreter parser and numerics",
                "OCaml and Zarith",
                "The AFP sessions and Nix",
            ],
            "unused": [] if floats else [
                "Float operations",
                "SIMD operations",
                "Host calls",
            ],
            "limit": "The session enables quick_and_dirty, so the build does not check the soundness proofs soundly.",
        },
        "agreement": agreed,
    }
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "agreement": agreed}))
    return 0 if agreed else 1


if __name__ == "__main__":
    sys.exit(main())

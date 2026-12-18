#!/usr/bin/env python3
"""Differentially test a Lean model of the scalar Cranelift interpreter ops.

The runner generates seeded input vectors, gets the scalar result from the
Cranelift interpreter through ``compiler-lab worker``, and checks a line-pinned
Lean model against those results. The model and the control source stay in the
run directory for replay.
"""

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
MASK = (1 << 64) - 1
EDGE = [
    0,
    1,
    2,
    3,
    7,
    8,
    15,
    16,
    31,
    32,
    63,
    64,
    65,
    127,
    128,
    255,
    0x7FFF_FFFF_FFFF_FFFF,
    0x8000_0000_0000_0000,
    0xFFFF_FFFF_FFFF_FFFF,
]
OPS = {
    "add": {
        "lean": "add",
        "expr": "x + y",
        "integer": 111,
        "engine": 330,
        "integer_text": "Op::Add => x.wrapping_add(rhs),",
        "engine_text": "Op::Add => builder.ins().iadd(x, rhs),",
    },
    "sub": {
        "lean": "sub",
        "expr": "x - y",
        "integer": 112,
        "engine": 331,
        "integer_text": "Op::Sub => x.wrapping_sub(rhs),",
        "engine_text": "Op::Sub => builder.ins().isub(x, rhs),",
    },
    "mul": {
        "lean": "mul",
        "expr": "x * y",
        "integer": 113,
        "engine": 332,
        "integer_text": "Op::Mul => x.wrapping_mul(rhs),",
        "engine_text": "Op::Mul => builder.ins().imul(x, rhs),",
    },
    "xor": {
        "lean": "xor",
        "expr": "x ^^^ y",
        "integer": 114,
        "engine": 333,
        "integer_text": "Op::Xor => x ^ rhs,",
        "engine_text": "Op::Xor => builder.ins().bxor(x, rhs),",
    },
    "and": {
        "lean": "band",
        "expr": "x &&& y",
        "integer": 115,
        "engine": 334,
        "integer_text": "Op::And => x & rhs,",
        "engine_text": "Op::And => builder.ins().band(x, rhs),",
    },
    "or": {
        "lean": "bor",
        "expr": "x ||| y",
        "integer": 116,
        "engine": 335,
        "integer_text": "Op::Or => x | rhs,",
        "engine_text": "Op::Or => builder.ins().bor(x, rhs),",
    },
    "shl": {
        "lean": "shl",
        "expr": "UInt64.shiftLeft x (y &&& 63)",
        "integer": 117,
        "engine": 340,
        "integer_text": "Op::Shl => x.wrapping_shl(shift),",
        "engine_text": "Op::Shl => builder.ins().ishl(x, shift),",
    },
    "shr": {
        "lean": "shr",
        "expr": "UInt64.shiftRight x (y &&& 63)",
        "integer": 118,
        "engine": 341,
        "integer_text": "Op::Shr => x.wrapping_shr(shift),",
        "engine_text": "Op::Shr => builder.ins().ushr(x, shift),",
    },
    "signed_shr": {
        "lean": "sshr",
        "expr": "Int64.toUInt64 (Int64.shiftRight (UInt64.toInt64 x) (Int64.ofUInt64 (y &&& 63)))",
        "integer": 119,
        "engine": 342,
        "integer_text": "Op::SignedShr => left.wrapping_shr(shift) as u64,",
        "engine_text": "Op::SignedShr => builder.ins().sshr(x, shift),",
    },
    "rotate_left": {
        "lean": "rotl",
        "expr": "let s := y &&& 63; if s == 0 then x else UInt64.lor (UInt64.shiftLeft x s) (UInt64.shiftRight x (64 - s))",
        "integer": 120,
        "engine": 343,
        "integer_text": "Op::RotateLeft => x.rotate_left(shift),",
        "engine_text": "Op::RotateLeft => builder.ins().rotl(x, shift),",
    },
}


class SplitMix64:
    def __init__(self, seed):
        self.state = seed & MASK

    def next(self):
        self.state = (self.state + 0x9E3779B97F4A7C15) & MASK
        value = self.state
        value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & MASK
        return value ^ (value >> 31)


def rotl64(value, shift):
    shift %= 64
    if shift == 0:
        return value
    return ((value << shift) | (value >> (64 - shift))) & MASK


def vectors(op_index, seed, count):
    rng = SplitMix64(seed + op_index)
    pairs = [(x, y) for x in EDGE for y in EDGE]
    while len(pairs) < count:
        pairs.append((rng.next(), rng.next()))
    return pairs[:count]


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n")


def fail(out, outcome, detail, **extra):
    receipt = {"schema": 1, "issue": 145, "outcome": outcome, "detail": detail}
    receipt.update(extra)
    write_json(out, receipt)
    print(json.dumps({"outcome": outcome, "detail": detail}))
    return 1


def check_pins(manifest):
    problems = []
    for pin in manifest["model_pins"]:
        path = ROOT / pin["file"]
        lines = path.read_text().splitlines()
        if pin["line"] > len(lines) or pin["text"] not in lines[pin["line"] - 1]:
            problems.append(
                f"{pin['file']}:{pin['line']} does not hold {pin['text']!r}"
            )
    return problems


def lean_model(manifest, results):
    lines = [
        "/- Generated by validation/interpret_model/run.py. -/",
        "set_option maxHeartbeats 0",
        "",
    ]
    for op in manifest["ops"]:
        entry = OPS[op]
        lines.extend(
            [
                f"-- src/integer.rs:{entry['integer']} {entry['integer_text']}",
                f"-- src/engine.rs:{entry['engine']} {entry['engine_text']}",
                f"def {entry['lean']} (x y : UInt64) : UInt64 := {entry['expr']}",
                "",
            ]
        )
    for op in manifest["ops"]:
        entry = OPS[op]
        lines.append(
            f"def {entry['lean']}Cases : List (UInt64 × UInt64 × UInt64) := ["
        )
        for x, y, expected in results[op]:
            lines.append(f"  ({x}, {y}, {expected}),")
        lines.append("]")
        lines.append(
            f"#guard {entry['lean']}Cases.all (fun (x, y, expected) => {entry['lean']} x y == expected)"
        )
        lines.append("")
    return "\n".join(lines)


def lean_control():
    return """def add (x y : UInt64) : UInt64 := x - y
#guard add 1 2 == 3
"""


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", type=Path, default=LANE / "manifest.json")
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/compiler-lab")
    parser.add_argument(
        "--lean",
        type=Path,
        default=ROOT / ".tools/lean4331/lean-4.33.1-darwin_aarch64/bin/lean",
    )
    parser.add_argument("--run-dir", type=Path, default=LANE / "run")
    parser.add_argument("--out", type=Path, default=LANE / "receipt.json")
    options = parser.parse_args()

    manifest_bytes = options.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest.get("schema") != 1:
        return fail(options.out, "fail", "The interpret-model manifest schema is not 1")
    if not options.binary.is_file():
        return fail(
            options.out, "unavailable", f"The compiler-lab binary is absent at {options.binary}"
        )
    if not options.lean.is_file():
        return fail(options.out, "unavailable", f"The Lean binary is absent at {options.lean}")
    pins = check_pins(manifest)
    if pins:
        return fail(options.out, "fail", "The model pins moved", problems=pins)

    commit = subprocess.run(
        ["git", "-C", str(ROOT), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    lean_version = subprocess.run(
        [str(options.lean), "--version"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    if "4.33.1" not in lean_version:
        return fail(
            options.out, "unverified", f"The Lean version is not 4.33.1: {lean_version}"
        )

    if options.run_dir.exists():
        shutil.rmtree(options.run_dir)
    options.run_dir.mkdir(parents=True)
    cases_dir = Path(tempfile.mkdtemp(prefix="interpret-model-cases-"))

    seed = manifest["seed"]
    results = {}
    worker_runs = 0
    for index, op in enumerate(manifest["ops"]):
        pairs = vectors(index, seed, manifest["vectors_per_op"])
        recovered = []
        for start in range(0, len(pairs), 128):
            chunk = pairs[start : start + 128]
            case = {
                "schema": 1,
                "seed": seed,
                "inputs": [[x, y] for x, y in chunk],
                "steps": [{"kind": "scalar", "op": op, "immediate": 0}],
            }
            case_path = cases_dir / f"{op}-{start // 128:02}.json"
            write_json(case_path, case)
            completed = subprocess.run(
                [
                    str(options.binary),
                    "worker",
                    "--case",
                    str(case_path),
                    "--mode",
                    "interpreter",
                ],
                capture_output=True,
                text=True,
            )
            worker_runs += 1
            if completed.returncode != 0:
                return fail(
                    options.out,
                    "fail",
                    "The interpreter worker failed",
                    case=str(case_path),
                    stderr=completed.stderr[-2000:],
                )
            values = json.loads(completed.stdout)["values"]
            if len(values) != len(chunk):
                return fail(
                    options.out,
                    "fail",
                    f"The worker returned {len(values)} values for {len(chunk)} inputs",
                    case=str(case_path),
                )
            for (x, y), value in zip(chunk, values):
                recovered.append((x, y, value ^ rotl64(y, 17)))
        results[op] = recovered

    model_path = options.run_dir / "model.lean"
    model_path.write_text(lean_model(manifest, results))
    lean_run = subprocess.run(
        [str(options.lean), str(model_path)],
        cwd=options.run_dir,
        capture_output=True,
        text=True,
    )
    lean_output = lean_run.stdout + lean_run.stderr
    if lean_output:
        (options.run_dir / "lean.txt").write_text(lean_output)
    if lean_run.returncode != 0:
        return fail(
            options.out,
            "fail",
            "The Lean model did not match the interpreter results",
            model=str(model_path),
            exit_code=lean_run.returncode,
            output=(lean_run.stdout + lean_run.stderr)[-4000:],
        )

    control_path = options.run_dir / "control.lean"
    control_path.write_text(lean_control())
    control_run = subprocess.run(
        [str(options.lean), str(control_path)],
        cwd=options.run_dir,
        capture_output=True,
        text=True,
    )
    (options.run_dir / "control.txt").write_text(control_run.stdout + control_run.stderr)
    if control_run.returncode == 0:
        return fail(
            options.out,
            "fail",
            "The deliberate model bug passed its guard",
            control=str(control_path),
        )

    shutil.rmtree(cases_dir, ignore_errors=True)
    receipt = {
        "schema": 1,
        "issue": 145,
        "outcome": "pass",
        "commit": commit,
        "manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "binary": {
            "path": str(options.binary.relative_to(ROOT)),
            "sha256": hashlib.sha256(options.binary.read_bytes()).hexdigest(),
        },
        "lean": {
            "path": str(options.lean.relative_to(ROOT)),
            "version": lean_version,
            "model_sha256": hashlib.sha256(model_path.read_bytes()).hexdigest(),
        },
        "seed": seed,
        "ops": manifest["ops"],
        "vectors_per_op": manifest["vectors_per_op"],
        "interpreter": {
            "mode": "interpreter",
            "worker_runs": worker_runs,
            "vectors": sum(len(value) for value in results.values()),
            "disagreements": 0,
        },
        "model": {
            "lean_exit": lean_run.returncode,
            "pins": len(manifest["model_pins"]),
            "control_exit": control_run.returncode,
        },
        "run_dir": str(options.run_dir.relative_to(ROOT)),
        "limits": [
            "The model covers ten scalar schema-1 operations.",
            "The vectors cover edge pairs and seeded random pairs.",
            "A passing model check is not an interpreter correctness proof.",
            "The result measures concrete differential agreement only."
        ],
    }
    write_json(options.out, receipt)
    print(json.dumps({"outcome": "pass", "vectors": receipt["interpreter"]["vectors"]}))
    return 0


if __name__ == "__main__":
    sys.exit(main())

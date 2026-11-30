#!/usr/bin/env python3
"""Run pinned wasm-smith modules and shrink a labeled fault."""

import argparse
import hashlib
import json
import shlex
import shutil
import sys
import tempfile
from collections import Counter
from pathlib import Path

from observations import CALLS, FUEL, LANE, ROOT, TYPED_F, call_row, fault_probe, run

SCHEMA = "compiler-lab.wasm-fuzz-receipt/v2"
PREDICATE = "winch-plus-one-i32/v2"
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


def coverage(wasm_tools, module, timeout):
    result = run([wasm_tools, "print", module], timeout)
    if result["exit"] != 0:
        return None
    return {name: result["stdout"].count(" " + name + " ") for name in ("br", "br_if", "br_table", "call")}


def corpus(tools, work, name, timeout):
    numeric = name == "numeric"
    profile = [*PROFILE, "--disallow-traps", "true"] if numeric else PROFILE
    exports = LANE / "fixtures" / "exports.wat"
    cases = []
    counts = Counter()
    word_calls = set()
    hashes = set()
    for seed in SEEDS:
        data = hashlib.shake_256(seed.encode()).digest(512) if numeric else seed.encode()
        module = work / f"{name}-{seed}.wasm"
        case = {"seed": seed, "input_sha256": hashlib.sha256(data).hexdigest()}
        cases.append(case)
        generation = run([tools["wasm_tools"], "smith", "--exports", exports, *profile, "-o", module], timeout, data)
        if generation["exit"] != 0 or not module.is_file():
            case.update(outcome="generator-failure", generator=generation)
            continue
        relative = module.relative_to(ROOT)
        rows = [call_row(tools, relative, call, timeout) for call in CALLS]
        case.update(module=str(relative), module_sha256=digest(module), rows=rows,
                    coverage=coverage(tools["wasm_tools"], relative, timeout))
        hashes.add(case["module_sha256"])
        for index, row in enumerate(rows):
            counts[row["verdict"]] += 1
            if row["verdict"] == "matched-word":
                word_calls.add(index)
        verdicts = {row["verdict"] for row in rows}
        if case["coverage"] is None or verdicts & {"error", "mismatch"}:
            case["outcome"] = "fail"
        elif "inconclusive-fuel" in verdicts:
            case["outcome"] = "inconclusive"
        else:
            case["outcome"] = "compared"
    ok = all(case["outcome"] in ("compared", "inconclusive") for case in cases)
    if numeric:
        ok = ok and len(word_calls) == len(CALLS) and len(hashes) == len(SEEDS)
    else:
        ok = ok and counts["matched-word"] + counts["matched-trap"] > 0
    return {
        "profile": profile, "seed_input": "SHAKE256(seed, 512 bytes)" if numeric else "UTF-8 seed",
        "cases": cases, "summary": {"distinct_modules": len(hashes), "rows": dict(counts), "accepted": ok},
    }


def predicate_spec():
    export, args, bits = CALLS[0]
    return {"kind": PREDICATE, "export": export, "args": args, "bits": bits, "fuel": FUEL,
            "caller_sha256": digest(TYPED_F)}


def fault_artifact(tools, module, timeout):
    probe = fault_probe(tools, module, timeout)
    row = call_row(tools, module, CALLS[0], timeout)
    words = probe["words"]
    reproduced = (words is not None and row["verdict"] == "matched-word"
                  and words["cranelift"] == row["engines"]["wasmi"]["value"])
    data = module.read_bytes()
    return {"sha256": hashlib.sha256(data).hexdigest(), "wasm_hex": data.hex(), "size": len(data),
            "probe": probe, "row": row, "reproduced": reproduced}


def reduce_fault(tools, work, cases, timeout):
    # Select a numeric f(3, 5), not a seed that only exercises a trap.
    case = next((case for case in cases if case.get("rows") and case["rows"][0]["verdict"] == "matched-word"), None)
    fault = {"predicate": predicate_spec(), "outcome": "not-reproduced"}
    if case is None:
        return fault
    original = ROOT / case["module"]
    fault.update(seed=case["seed"], original=fault_artifact(tools, original, timeout))
    if not fault["original"]["reproduced"]:
        return fault
    # wasm-tools takes a single predicate executable. Quote every fixed argument.
    script = work / "fault.sh"
    prefix = [sys.executable, str(Path(__file__).resolve()), "--wasmtime", tools["wasmtime"],
              "--timeout", str(timeout), "--predicate"]
    script.write_text("#!/bin/sh\nexec " + shlex.join(prefix) + ' "$1"\n')
    script.chmod(0o755)
    reduced = work / "reduced-i32.wasm"
    reduced.unlink(missing_ok=True)
    shrink = run([tools["wasm_tools"], "shrink", "--attempts", "64", str(script), original, "-o", reduced], timeout)
    fault.update(shrink=shrink, outcome="shrink-failure")
    if shrink["exit"] == 0 and reduced.is_file():
        artifact = fault_artifact(tools, reduced, timeout)
        fault["shrunken"] = artifact
        if artifact["reproduced"] and artifact["size"] < fault["original"]["size"]:
            fault["outcome"] = "shrunk"
    return fault


def replay(previous, tools, identities, timeout):
    """Replay the retained bytes. Do not regenerate either module."""
    checks = {"schema": previous.get("schema") == SCHEMA}
    fault = previous.get("fault") or {}
    checks["predicate"] = fault.get("predicate") == predicate_spec() and fault.get("outcome") == "shrunk"
    checks["tools"] = all(identities[name] == previous.get("tools", {}).get(name) for name in identities)
    observed = {}
    if all(checks.values()):
        with tempfile.TemporaryDirectory(prefix="wasm-replay-") as temp:
            for label in ("original", "shrunken"):
                saved = fault.get(label, {})
                try:
                    data = bytes.fromhex(saved["wasm_hex"])
                except (KeyError, ValueError, TypeError):
                    data = b""
                checks[label] = (bool(data) and len(data) == saved.get("size")
                                 and hashlib.sha256(data).hexdigest() == saved.get("sha256"))
                if checks[label]:
                    path = Path(temp) / f"{label}.wasm"
                    path.write_bytes(data)
                    actual = fault_artifact(tools, path, timeout)
                    observed[label] = actual
                    checks[label] = actual["reproduced"] and actual == saved
            checks["smaller"] = (all(label in observed for label in ("original", "shrunken"))
                                 and observed["shrunken"]["size"] < observed["original"]["size"])
    return {"checks": checks, "observed": observed, "status": "pass" if all(checks.values()) else "fail"}


def controls(tools, work, timeout):
    validate = [tools["wasm_tools"], "validate"]
    invalid = work / "invalid.wasm"
    invalid.write_bytes(b"\x00asm\x01\x00\x00\x00\xff\xff\xff\xff")
    simd = work / "simd.wat"
    simd.write_text('(module (func (export "f") (result i32) (i32x4.extract_lane 0 (v128.const i32x4 3 3 3 3))))')
    missing = work / "missing.wasm"
    def rejected(args):
        code = run([*validate, *args], timeout)["exit"]
        return code is not None and code > 0

    return {
        "malformed": not missing.exists() and rejected([missing]),
        "invalid": rejected([invalid]),
        "unsupported": run([*validate, simd], timeout)["exit"] == 0 and rejected(["--features=-simd,-relaxed-simd", simd]),
        "missing_engine": run([work / "missing-wasmtime", "--version"], timeout).get("error") == "unavailable",
    }


def campaign(tools, timeout):
    work = ROOT / "runs" / "wasm-fuzz"
    work.mkdir(parents=True, exist_ok=True)
    corpora = {name: corpus(tools, work, name, timeout) for name in ("legacy", "numeric")}
    fault = reduce_fault(tools, work, corpora["numeric"]["cases"], timeout)
    loop = call_row(tools, LANE / "fixtures" / "loop.wat", CALLS[0], timeout, fuel=1000)
    module = LANE / "fixtures" / "branch.wat"
    branch = {"coverage": coverage(tools["wasm_tools"], module, timeout),
              "rows": [call_row(tools, module, call, timeout) for call in CALLS]}
    branch_ok = all(row["verdict"] == "matched-word" and row["engines"]["cranelift"]["value"] == expected
                    for row, expected in zip(branch["rows"], (3, 0, 7), strict=True))
    control = controls(tools, work, timeout)
    ok = (all(result["summary"]["accepted"] for result in corpora.values()) and fault["outcome"] == "shrunk"
          and all(r["kind"] == "fuel" for r in loop["engines"].values()) and branch_ok
          and branch["coverage"] is not None and all(control.values()))
    return {"fuel_per_call": FUEL, "exports_sha256": digest(LANE / "fixtures" / "exports.wat"), "corpora": corpora,
            "fault": fault, "fuel_control": loop, "branch_control": branch, "controls": control,
            "status": "pass" if ok else "fail"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wasm-tools", default="wasm-tools")
    parser.add_argument("--wasmtime", default="wasmtime")
    parser.add_argument("--wasmi", default="wasmi")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--replay", type=Path, help="Replay the original and reduced modules embedded in a v2 receipt")
    mode.add_argument("--predicate", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--timeout", type=float, default=120)
    args = parser.parse_args()
    if not 0 < args.timeout <= 3600:
        parser.error("--timeout must be positive and at most 3600 seconds")
    if args.predicate:
        probe = fault_probe({"wasmtime": args.wasmtime}, args.predicate.resolve(), args.timeout)
        return 0 if probe["words"] is not None else 1
    out = args.out or LANE / ("receipt-replay.json" if args.replay else "receipt.json")
    if args.replay and out.resolve() == args.replay.resolve():
        parser.error("--out must differ from --replay")
    identities = {}
    tools = {}
    for name in (("wasmtime", "wasmi") if args.replay else ("wasm_tools", "wasmtime", "wasmi")):
        binary = shutil.which(getattr(args, name))
        if binary:
            tools[name] = str(Path(binary).resolve())
            version = run([tools[name], "--version"], args.timeout)
            if version["exit"] == 0 and version["stdout"].strip():
                identities[name] = {"version": version["stdout"].strip(), "sha256": digest(tools[name])}
                continue
        identities[name] = {"error": "unavailable", "requested": getattr(args, name)}
    if any("error" in identity for identity in identities.values()):
        result = {"status": "unavailable"}
    elif args.replay:
        previous = json.loads(args.replay.read_text())
        result = replay(previous, tools, identities, args.timeout)
        result["receipt_sha256"] = digest(args.replay)
    else:
        result = campaign(tools, args.timeout)
    receipt = {"schema": "compiler-lab.wasm-fuzz-replay/v2" if args.replay else SCHEMA, "tools": identities, **result}
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    for name, entry in result.get("corpora", {}).items():
        print(f"{name}: {entry['summary']}")
    print(f"wasm-fuzz: {result['status']}. Report: {out}")
    return 0 if result["status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

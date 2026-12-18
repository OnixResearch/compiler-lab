#!/usr/bin/env python3
"""Compare runtime Wasm f32.add encodings with a pinned SoftFloat oracle."""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile

LANE = Path(__file__).resolve().parent
ROOT = LANE.parents[1]
if __package__ in (None, ""):
    sys.path.insert(0, str(ROOT))
from validation.wasm_f32_add import oracle
from validation.wasm_fuzz.observations import ENGINES, FUEL, invoke, run

SCHEMA = "compiler-lab.wasm-f32-add/v1"
MODULE_SHA256 = "5c4316a31423303ebeab53c2318729083d11028d9899c7cdd01032f887c49224"
VECTORS_SHA256 = "44cabfb193d62c2ad168553b4b8ec15e7cef21d1ed5bd42d1b43e87edc057028"
EXPORT = "add_bits"


def unsupported(left, right):
    # r[impl wasm_add.bound_inputs]
    a, b = left & 0x7fffffff, right & 0x7fffffff
    if max(a, b) > 0x7f800000:
        return "NaN operand"
    if a == b == 0x7f800000 and left != right:
        return "opposite infinities"
    return None


def signed_i32(word):
    # The CLIs take signed i32 literals, never decimal floating-point operands.
    return word if word < (1 << 31) else word - (1 << 32)


def compare(expected, observed):
    # r[impl wasm_add.result_bits]
    return {"expected": expected, "observed": observed,
            "status": "match" if expected == observed else "mismatch"}


def check_row(vector, reference, tools, engines, module, timeout):
    left, right = vector["left"], vector["right"]
    args = [int(left, 16), int(right, 16)]
    row = {"name": vector["name"], "left": left, "right": right, "engines": {}}
    reason = unsupported(*args)
    if reason != vector.get("unsupported"):
        return {**row, "status": "admission-error", "reason": reason}
    if reason:
        return {**row, "status": "unsupported", "reason": reason}

    result = run([reference, left, right], timeout)
    row["oracle"] = result
    # The oracle echoes the two words it actually parsed before its result.
    match = re.fullmatch(f"{left} {right} ([0-9a-f]{{8}})\n", result["stdout"])
    if result["exit"] != 0 or not match:
        return {**row, "status": "oracle-error"}
    expected = match[1]
    if (int(expected, 16) & 0x7fffffff) > 0x7f800000:
        return {**row, "status": "oracle-error", "reason": "NaN result for admitted operands"}
    if "hand" in vector:
        row["hand_check"] = compare(vector["hand"], expected)
        if row["hand_check"]["status"] != "match":
            return {**row, "status": "oracle-mismatch"}
    call = (EXPORT, [signed_i32(word) for word in args], 32)
    row["i32_args"] = call[1]
    for engine in engines:
        output = invoke(tools, engine, module, call, FUEL, timeout)
        if output["kind"] == "word":
            entry = compare(expected, f"{output['value']:08x}")
        else:
            entry = {"expected": expected, "observed": None, "status": output["kind"]}
        row["engines"][engine] = {**entry, "process": output}
    row["status"] = "match" if all(r["status"] == "match" for r in row["engines"].values()) else "fail"
    return row


def planted_controls(rows, engine):
    controls = {}
    by_name = {r["name"]: r for r in rows}
    for label, name in (("flush-subnormal", "two-subnormals"), ("clear-zero-sign", "negative-zero")):
        entry = by_name[name]["engines"].get(engine)
        if not entry or entry["status"] != "match":
            controls[label] = {"status": "no-baseline"}
            continue
        original = int(entry["observed"], 16)
        changed = original
        if label == "flush-subnormal" and 0 < (original & 0x7fffffff) < 0x00800000:
            changed = original & 0x80000000
        elif label == "clear-zero-sign" and original == 0x80000000:
            changed = 0
        controls[label] = {"row": name, "engine": engine, "original": entry["observed"],
                           **compare(entry["expected"], f"{changed:08x}")}
    return controls


def resolve_tools(args, engines, identity):
    programs = {"wasm-tools": args.wasm_tools}
    if any(name != "wasmi" for name in engines):
        programs["wasmtime"] = args.wasmtime
    if "wasmi" in engines:
        programs["wasmi"] = args.wasmi
    tools = {}
    for name, requested in programs.items():
        path = shutil.which(str(requested))
        if path is not None:
            path = str(Path(path).resolve())
            version = run([path, "--version"], args.timeout)
            if version["exit"] == 0 and version["stdout"].strip():
                identity[name] = {"version": version["stdout"].strip(), "sha256": oracle.digest(path)}
                tools[name] = path
                continue
        identity[name] = {"status": "unavailable", "requested": str(requested)}
    return tools


def campaign(args, previous, result):
    if previous is not None:
        if previous.get("schema") != SCHEMA or previous.get("mode") != "campaign" or previous.get("status") != "pass":
            raise ValueError("Replay needs a passing f32.add campaign receipt")
    engines = args.engine if args.engine is not None else (
        previous["identity"]["engines"] if previous is not None else list(ENGINES)
    )
    if not engines or len(set(engines)) != len(engines) or any(e not in ENGINES for e in engines):
        raise ValueError("Select distinct engines from cranelift, winch and wasmi")
    identity = {"engines": engines, "tools": {}, "fuel": FUEL, "export": EXPORT}
    result["identity"] = identity
    tools = resolve_tools(args, engines, identity["tools"])
    if len(tools) != len(identity["tools"]):
        result.update(status="unavailable", detail="A selected tool is unavailable. No rows ran.")
        return
    try:
        reference, identity["oracle"] = oracle.load(args.oracle_dir)
    except FileNotFoundError as error:
        result.update(status="unavailable", detail=f"Missing oracle input: {error.filename}")
        return
    raw = (LANE / "vectors.json").read_bytes()
    if hashlib.sha256(raw).hexdigest() != VECTORS_SHA256:
        raise ValueError("The ordered f32.add corpus differs from its pin")
    vectors = json.loads(raw)
    identity["corpus"] = {"sha256": VECTORS_SHA256, "vectors": vectors}
    with tempfile.TemporaryDirectory(prefix="wasm-f32-add-") as temp:
        module = Path(temp) / "add.wasm"
        parsed = run([tools["wasm-tools"], "parse", LANE / "add.wat", "-o", module], args.timeout)
        if parsed["exit"] != 0:
            result.update(status="fail", module_build=parsed)
            return
        data = module.read_bytes()
        if hashlib.sha256(data).hexdigest() != MODULE_SHA256:
            raise ValueError("The binary f32.add module differs from its pin")
        identity["module"] = {"sha256": MODULE_SHA256, "wasm_hex": data.hex()}
        if previous is not None and previous.get("identity") != identity:
            raise ValueError("Replay identity mismatch. No rows ran.")
        rows = [check_row(v, reference, tools, engines, module, args.timeout) for v in vectors]
    controls = planted_controls(rows, engines[0])
    counts = Counter(r["status"] for r in rows)
    ok = (counts["match"] > 0 and all(k in ("match", "unsupported") for k in counts)
          and all(c["status"] == "mismatch" for c in controls.values()))
    result.update(rows=rows, counts=dict(counts), controls=controls, status="pass" if ok else "fail")
    if previous is not None:
        for field in ("rows", "counts", "controls"):
            if previous.get(field) != result[field]:
                raise ValueError(f"Replay differs from the recorded {field}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    bin_dir = ROOT / ".tools" / "wasm-fuzz" / "bin"
    parser.add_argument("--wasm-tools", default=bin_dir / "wasm-tools")
    parser.add_argument("--wasmtime", default=bin_dir / "wasmtime")
    parser.add_argument("--wasmi", default=bin_dir / "wasmi")
    parser.add_argument("--oracle-dir", type=Path, default=oracle.DEFAULT_ROOT)
    parser.add_argument("--engine", choices=ENGINES, action="append", help="Select one engine. Repeat to select more.")
    parser.add_argument("--timeout", type=float, default=15, help="Time limit in seconds per command")
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--out", type=Path, help="Write a JSON receipt under this path")
    args = parser.parse_args()
    if not 0 < args.timeout <= 3600:
        parser.error("--timeout must be positive and at most 3600 seconds")
    out = args.out or ROOT / "runs" / "wasm-f32-add" / ("replay.json" if args.replay else "receipt.json")
    if args.replay and out.resolve() == args.replay.resolve():
        parser.error("--out must differ from --replay")
    result = {"schema": SCHEMA, "mode": "replay" if args.replay else "campaign", "rows": []}
    try:
        previous = None
        if args.replay:
            raw = args.replay.read_bytes()
            previous = json.loads(raw)
            if not isinstance(previous, dict):
                raise ValueError("Replay needs a receipt object")
            result["replay_sha256"] = hashlib.sha256(raw).hexdigest()
        campaign(args, previous, result)
    except (ValueError, KeyError, OSError, TypeError) as error:
        result.update(status="fail", detail=str(error))
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, indent=2) + "\n")
    print(f"f32.add {result['mode']}: {result['status']} {result.get('counts', {})}. Receipt: {out}")
    if "detail" in result:
        print(result["detail"], file=sys.stderr)
    return 0 if result["status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Check a Case rewrite before installation. Use --control or --request to create a receipt."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[2]
if not __package__:
    sys.path.insert(0, str(ROOT))
from validation.rewrite_effects import gate, value


def xor(immediate):
    return {"kind": "scalar", "op": "xor", "immediate": immediate}


def term(steps, schema=1, buffers=None, result="acc"):
    program = {"schema": schema, "steps": steps, "return": result}
    if buffers is not None:
        program["buffers"] = buffers
    return program


def control(name):
    pair = [xor(5), xor(5)]
    load = {"kind": "load", "index": 1}
    store = {"kind": "store", "index": 0}
    buffers = {"input": [19, 37], "output_len": 2}
    stores = term([load, store, *pair[:1], store, *pair[1:]], buffers=buffers)
    original, candidate, decision, reason, comparisons = {
        "pure": (term(pair), term([]), "admitted", "pure_xor_cancellation", (True, True)),
        "changed-type": (term(pair), term([], result=["low32", "acc"]),
                         "refuted", "type_changed", (None, None)),
        "unknown-effect": (term(pair), term([{"kind": "foreign", "effects": [], "pure": True}]),
                           "refuted", "unknown_signature", (None, None)),
        "store-omission": (stores, term([load, store, *pair], buffers=buffers),
                           "refuted", "memory_effect_changed", (True, False)),
        "store-order": (stores, term([load, pair[0], store, pair[1], store], buffers=buffers),
                        "refuted", "memory_effect_changed", (True, False)),
        "checksum-update": (term(pair, schema=2), term([], schema=2),
                            "refuted", "observation_changed", (False, True)),
    }[name]
    request = {"rule": value.RULE, "at": 0,
               "inputs": [[0, 0], [1, 3], [(1 << 64) - 1, 1 << 63]],
               "original": original, "candidate": candidate}
    return request, (decision, reason, comparisons)


def replay_side(compiler_lab, term, inputs, signature, work):
    if "unknown" in signature or signature["output"] != "u64":
        return {"status": "not_lowerable"}
    case = {"schema": term["schema"], "steps": term["steps"], "seed": 0, "inputs": inputs}
    if "buffers" in term:
        case["buffers"] = term["buffers"]
    stride = 1 + case.get("buffers", {}).get("output_len", 0)
    record = {"case_sha256": value.digest(case), "words_per_row": stride}
    bundle = work / "bundle"
    bundle.mkdir(parents=True)
    (bundle / "case.json").write_text(value.canonical(case), encoding="utf-8")
    (bundle / "config.json").write_text(value.canonical({
        "schema": 1, "lane": "clif", "daemons": [],
        "toolchain": "1.99.0", "timeout_ms": 30000,
    }), encoding="utf-8")
    out = work / "out"
    try:
        completed = subprocess.run([str(compiler_lab), "replay", str(bundle), "--out", str(out)],
                                   capture_output=True, text=True, timeout=120, check=False)
        if completed.returncode != 0:
            raise ValueError(completed.stderr.strip() or completed.stdout.strip()
                             or f"Replay exit {completed.returncode}.")
        report = json.loads((out / "report.json").read_text(encoding="utf-8"))
        words = report["expected"]
        if (not isinstance(words, list) or len(words) != stride * len(inputs)
                or not all(map(gate.is_word, words))):
            raise ValueError("The replay returned an invalid observation vector.")
        observations = report["observations"]
        if (not observations or any(item["outcome"] != "pass" or item["values"] != words
                                    for item in observations)):
            raise ValueError("The replay backends do not match all model words.")
    except (OSError, subprocess.TimeoutExpired, ValueError, TypeError, KeyError) as error:
        return {**record, "status": "unavailable", "detail": str(error)}
    return {**record, "status": "checked", "words": words,
            "backends": sorted(item["backend"] for item in observations)}


def check(request, compiler_lab):
    record = gate.inspect(request)
    with tempfile.TemporaryDirectory(prefix="rewrite-effects-") as work:
        original, candidate = (replay_side(compiler_lab, request[side], request["inputs"],
                                           record["signatures"][side], Path(work) / side)
                               for side in ("original", "candidate"))
    both_checked = original["status"] == candidate["status"] == "checked"
    returns_match = outputs_match = same = None
    if both_checked:
        def partition(side):
            stride = side["words_per_row"]
            words = side["words"]
            return (words[::stride], [words[i+1:i+stride] for i in range(0, len(words), stride)])

        before_returns, before_outputs = partition(original)
        after_returns, after_outputs = partition(candidate)
        returns_match = before_returns == after_returns
        outputs_match = before_outputs == after_outputs
        same = returns_match and outputs_match
    record["replay"] = {"checker": "compiler-lab replay", "binding": record["binding"],
                        "original": original, "candidate": candidate, "words_match": same,
                        "returns_match": returns_match, "outputs_match": outputs_match}
    if record["decision"] == "value_checked":
        if same is True:
            record["decision"] = "admitted"
        elif same is False:
            record.update(decision="refuted", reason="replay_disagrees")
        else:
            record.update(decision="unavailable", reason="replay_unavailable")
    return record


def load_json(path):
    def unique(pairs):
        result = {}
        for key, item in pairs:
            if key in result:
                raise ValueError(f"Duplicate JSON field: {key}.")
            result[key] = item
        return result

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)


CONTROLS = ("pure", "changed-type", "unknown-effect", "store-omission", "store-order",
            "checksum-update")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--control", choices=CONTROLS, help="run a control and check its verdict")
    source.add_argument("--request", type=Path, help="check a JSON request")
    source.add_argument("--recheck", type=Path, help="regenerate and compare a retained receipt")
    parser.add_argument("--out", type=Path, help="new receipt path, required for control or request")
    parser.add_argument("--compiler-lab", type=Path, default=ROOT / "target/debug/compiler-lab")
    args = parser.parse_args()
    if not (args.out or args.recheck):
        parser.error("--out is required for --control and --request")
    try:
        if args.control:
            request, expected = control(args.control)
        elif args.recheck:
            previous = load_json(args.recheck)
            request = previous["request"]
        else:
            request = load_json(args.request)
        report = check(request, args.compiler_lab.resolve())
        replay = report["replay"]
        available = all(replay[side]["status"] != "unavailable" for side in ("original", "candidate"))
        observed = (report["decision"], report["reason"], replay["words_match"])
        if args.control:
            comparisons = replay["returns_match"], replay["outputs_match"]
            success = (available and replay["original"]["status"] == "checked"
                       and (*observed[:2], comparisons) == expected)
        elif args.recheck:
            success = available and value.canonical(report) == value.canonical(previous)
        else:
            success = report["decision"] == "admitted"
        if args.out:
            with args.out.open("x", encoding="utf-8") as out:
                json.dump(report, out, indent=2, sort_keys=True, allow_nan=False)
                out.write("\n")
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(error, file=sys.stderr)
        return 1
    print(json.dumps({"decision": observed[0], "reason": observed[1], "words_match": observed[2],
                      "passed": success}))
    return 0 if success else 1


if __name__ == "__main__":
    raise SystemExit(main())

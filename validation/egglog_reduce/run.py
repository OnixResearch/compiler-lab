#!/usr/bin/env python3
"""Reduce a schema-1 scalar case with egglog under a model predicate.

The predicate is the final model output on every input. A compiler-failure
reduction needs a retained failure bundle and is out of scope here.
"""

import argparse
import importlib.util
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
EGGLOG = ROOT / ".tools/egglog/bin/egglog"
COMPILER_LAB = ROOT / "target/debug/compiler-lab"
PIN = "d89bc58a"


def load_bridge():
    path = ROOT / "validation/egglog_case/run.py"
    spec = importlib.util.spec_from_file_location("egglog_case", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def unavailable(reason, out):
    receipt = {"outcome": "unavailable", "detail": reason}
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def reduce_once(bridge, egglog, steps, rules, timeout):
    tree = bridge.term_for(steps)
    extracted = bridge.run_egglog(egglog, tree, rules, timeout)
    return extracted, bridge.linearize(extracted)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--egglog", default=str(EGGLOG))
    parser.add_argument("--compiler-lab", default=str(COMPILER_LAB))
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--out", default=str(LANE / "receipt.json"))
    args = parser.parse_args()
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    out.parent.mkdir(parents=True, exist_ok=True)
    egglog = Path(args.egglog)
    if not egglog.is_absolute():
        egglog = ROOT / egglog
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    for label, path in [("egglog", egglog), ("compiler lab", compiler_lab)]:
        if not path.is_file():
            return unavailable(f"The {label} binary is absent at {path}", out)
    version = subprocess.run(
        [str(egglog), "--version"], capture_output=True, text=True, check=False
    ).stdout.strip()
    if PIN not in version:
        return unavailable(f"The egglog build changed: {version}", out)

    bridge = load_bridge()
    original_steps = [
        bridge.mixed_step(),
        bridge.mixed_step(),
        bridge.mixed_step(immediate=1),
        bridge.mixed_step(immediate=1),
    ]
    original_case = bridge.case(original_steps)
    original_work = Path(tempfile.mkdtemp(prefix="egglog-reduce-original-"))
    original = bridge.replay(compiler_lab, original_case, original_work, args.timeout)

    extracted, reduced_steps = reduce_once(
        bridge, egglog, original_steps, bridge.RULES, args.timeout
    )
    reduced_case = bridge.case(reduced_steps)
    reduced_work = Path(tempfile.mkdtemp(prefix="egglog-reduce-reduced-"))
    reduced = bridge.replay(compiler_lab, reduced_case, reduced_work, args.timeout)

    odd_steps = [
        bridge.mixed_step(),
        bridge.mixed_step(),
        bridge.mixed_step(immediate=1),
    ]
    odd_extracted, odd_reduced = reduce_once(
        bridge, egglog, odd_steps, bridge.RULES, args.timeout
    )
    odd_original_work = Path(tempfile.mkdtemp(prefix="egglog-reduce-odd-original-"))
    odd_original = bridge.replay(
        compiler_lab, bridge.case(odd_steps), odd_original_work, args.timeout
    )
    odd_reduced_work = Path(tempfile.mkdtemp(prefix="egglog-reduce-odd-reduced-"))
    odd_replay = bridge.replay(
        compiler_lab, bridge.case(odd_reduced), odd_reduced_work, args.timeout
    )

    wrong_extracted, wrong_steps = reduce_once(
        bridge, egglog, original_steps, bridge.WRONG_RULES, args.timeout
    )
    wrong_work = Path(tempfile.mkdtemp(prefix="egglog-reduce-wrong-"))
    wrong_replay = bridge.replay(
        compiler_lab, bridge.case(wrong_steps), wrong_work, args.timeout
    )

    predicate = original["expected"] == reduced["expected"]
    observations = original["observations"] == reduced["observations"]
    controls = {
        "odd": {
            "steps": odd_reduced,
            "removed": len(odd_steps) - len(odd_reduced),
            "predicate": odd_original["expected"] == odd_replay["expected"],
        },
        "wrong-rule": {
            "steps": wrong_steps,
            "predicate": wrong_replay["expected"] == original["expected"],
        },
    }
    receipt = {
        "schema": 1,
        "egglog": {"path": str(egglog), "version": version,
                   "sha256": bridge.digest(egglog)},
        "case": {
            "schema": 1,
            "original_steps": len(original_steps),
            "reduced_steps": len(reduced_steps),
            "removed_steps": len(original_steps) - len(reduced_steps),
            "extracted": bridge.render_term(extracted),
            "steps": reduced_steps,
        },
        "predicate": {
            "kind": "final-model-output-on-every-input",
            "inputs": len(bridge.INPUTS),
            "met": predicate,
        },
        "replay": {
            "original": original,
            "reduced": reduced,
            "predicate": predicate,
            "observations_match": observations,
        },
        "controls": controls,
        "limits": [
            "The predicate is the final model output, not a compiler failure.",
            "The bridge accepts schema-1 mixed scalar steps only.",
            "The rules cancel xor, add, and sub pairs.",
            "A compiler-failure reduction needs a retained failure bundle.",
        ],
    }
    receipt["outcome"] = (
        "pass"
        if predicate
        and observations
        and controls["odd"]["predicate"]
        and controls["odd"]["removed"] > 0
        and not controls["wrong-rule"]["predicate"]
        else "failed"
    )
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({
        "outcome": receipt["outcome"],
        "removed_steps": receipt["case"]["removed_steps"],
        "predicate": predicate,
        "observations_match": observations,
        "wrong_rule_differs": not controls["wrong-rule"]["predicate"],
    }))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

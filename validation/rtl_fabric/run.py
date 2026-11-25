#!/usr/bin/env python3
"""Run the fabric scenarios and check every cycle against the reference model."""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from reference import initial, step

LINE = re.compile(
    r"cycle (\d+) in x=([01x]) xv=([01x]) y=([01x]) yv=([01x]) \| "
    r"a=([01x])([01x]) b=([01x])([01x]) t=([01x])([01x]) "
    r"c=([01x])([01x]) d=([01x])([01x]) s=([01x])([01x]) \| "
    r"out=([01x]) ov=([01x])"
)

SCENARIOS = [
    {"name": "both-one", "xv": 1, "yv": 1, "xd": 0, "yd": 0, "rst_at": 0, "expect": 1},
    {"name": "x-only", "xv": 1, "yv": 0, "xd": 0, "yd": 2, "rst_at": 0, "expect": 0},
    {"name": "y-only", "xv": 0, "yv": 1, "xd": 0, "yd": 0, "rst_at": 0, "expect": 0},
    {"name": "y-first", "xv": 1, "yv": 1, "xd": 2, "yd": 0, "rst_at": 0, "expect": 1},
    {"name": "both-zero", "xv": 0, "yv": 0, "xd": 0, "yd": 0, "rst_at": 0, "expect": 0},
    {"name": "reset-mid-job", "xv": 1, "yv": 1, "xd": 0, "yd": 2, "rst_at": 4, "expect": None},
]

CONTROLS = [
    {"name": "wrong-nand", "find": "t_val <= ~(a_val & b_val);",
     "replace": "t_val <= (a_val | b_val);", "expect": "state mismatch"},
    {"name": "omitted-duplication", "find": "c_have <= 1; c_val <= t_val;",
     "replace": "c_have <= 0; c_val <= t_val;", "expect": "no result"},
    {"name": "changed-adjacency", "find": "d_val <= t_val;",
     "replace": "d_val <= a_val;", "expect": "state mismatch"},
]


def run_rtl(iverilog, vvp, source, tb, scenario):
    binary = Path("/tmp/rtl_fabric_%d.vvp" % abs(hash((str(source), scenario["name"]))) )
    compile_run = subprocess.run([iverilog, "-o", str(binary), str(source), str(tb)],
                                 capture_output=True, text=True)
    if compile_run.returncode != 0:
        return None, compile_run.stderr
    args = [str(binary)] + [f"+{key}={scenario[key]}" for key in ("xv", "yv", "xd", "yd", "rst_at")]
    executed = subprocess.run([vvp, *args], capture_output=True, text=True)
    return executed.stdout, executed.stderr


def check_trace(output, expect, scenario_reset=0):
    rows = []
    for line in output.splitlines():
        match = LINE.match(line)
        if match:
            rows.append(match.groups())
    # The printed rows sample the state before each clock edge.
    state = initial()
    problems = []
    for groups in rows:
        cycle = int(groups[0])
        x_in, x_valid, y_in, y_valid = (int(groups[1]), int(groups[2]),
                                        int(groups[3]), int(groups[4]))
        recorded = {
            "a": (groups[5], groups[6]),
            "b": (groups[7], groups[8]),
            "t": (groups[9], groups[10]),
            "c": (groups[11], groups[12]),
            "d": (groups[13], groups[14]),
            "s": (groups[15], groups[16]),
            "out": (groups[18], groups[17]),
        }
        # The display samples each register before the clock edge updates.
        rst = 1 if cycle == 1 else 0
        if scenario_reset and cycle == scenario_reset + 2:
            rst = 1
        for name, value in recorded.items():
            if "x" in value:
                continue
            numeric = tuple(int(item) for item in value)
            if numeric != state[name]:
                problems.append({"cycle": cycle, "field": name,
                                 "expected": state[name], "recorded": numeric})
        state = step(state, x_in, x_valid, y_in, y_valid, rst)
    outputs = [int(groups[17]) for groups in rows if groups[18] == "1"]
    publish_cycles = [int(groups[0]) for groups in rows if groups[18] == "1"]
    if expect is None:
        result_ok = outputs == []
        bound_ok = True
    else:
        result_ok = outputs == [expect]
        bound_ok = bool(publish_cycles) and publish_cycles[0] <= 12
    return {
        "cycles": rows[-1][0] if rows else 0,
        "state_problems": problems,
        "published_count": len(outputs),
        "outputs": outputs,
        "result_ok": result_ok,
        "bound_ok": bound_ok,
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--iverilog", default="iverilog")
    parser.add_argument("--vvp", default="vvp")
    parser.add_argument("--out", type=Path,
                        default=Path(__file__).resolve().parent / "receipt.json")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent

    results = []
    for scenario in SCENARIOS:
        output, error = run_rtl(args.iverilog, args.vvp, root / "fabric.v", root / "tb2.v", scenario)
        if output is None:
            results.append({"name": scenario["name"], "outcome": "tool-failure", "error": error})
            continue
        checked = check_trace(output, scenario["expect"], scenario["rst_at"])
        checked["name"] = scenario["name"]
        checked["outcome"] = ("pass" if checked["result_ok"] and checked["bound_ok"]
                              and not checked["state_problems"] else "fail")
        results.append(checked)

    controls = []
    source = (root / "fabric.v").read_text()
    for control in CONTROLS:
        if source.count(control["find"]) != 1:
            controls.append({"name": control["name"], "outcome": "skipped"})
            continue
        mutant = root / f"mutant-{control['name']}.v"
        mutant.write_text(source.replace(control["find"], control["replace"]))
        try:
            output, error = run_rtl(args.iverilog, args.vvp, mutant, root / "tb2.v", SCENARIOS[0])
            if output is None:
                controls.append({"name": control["name"], "outcome": "tool-failure", "error": error})
                continue
            checked = check_trace(output, SCENARIOS[0]["expect"], SCENARIOS[0]["rst_at"])
            detected = bool(checked["state_problems"]) or not checked["result_ok"]
            controls.append({"name": control["name"], "detected": detected,
                             "outcome": "pass" if detected else "fail"})
        finally:
            mutant.unlink(missing_ok=True)

    receipt = {
        "schema": 1,
        "issue": 182,
        "scenarios": results,
        "controls": controls,
        "outcome": "pass" if all(r["outcome"] == "pass" for r in results)
        and all(c["outcome"] == "pass" for c in controls) else "fail",
        "limit": "Bounded single-clock simulation only. No synthesis, timing, energy, or physical claim.",
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"],
                      "scenarios": {r["name"]: r["outcome"] for r in results},
                      "controls": {c["name"]: c["outcome"] for c in controls}}, indent=2))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

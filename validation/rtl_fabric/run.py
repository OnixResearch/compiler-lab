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
    {"name": "both-one", "xv": 1, "yv": 1, "xd": 0, "yd": 0, "rst_at": 0, "expect": 1,
     "commits": ["load-a", "load-b", "nand", "dup", "join", "publish"]},
    {"name": "x-only", "xv": 1, "yv": 0, "xd": 0, "yd": 2, "rst_at": 0, "expect": 0,
     "commits": ["load-a", "idle", "load-b", "nand", "dup", "join", "publish"]},
    {"name": "y-only", "xv": 0, "yv": 1, "xd": 0, "yd": 0, "rst_at": 0, "expect": 0},
    {"name": "y-first", "xv": 1, "yv": 1, "xd": 2, "yd": 0, "rst_at": 0, "expect": 1,
     "commits": ["load-b", "idle", "load-a", "nand", "dup", "join", "publish"]},
    {"name": "both-zero", "xv": 0, "yv": 0, "xd": 0, "yd": 0, "rst_at": 0, "expect": 0},
    {"name": "reset-mid-job", "xv": 1, "yv": 1, "xd": 0, "yd": 2, "rst_at": 4, "expect": None},
    {"name": "reset-after-nand", "xv": 1, "yv": 1, "xd": 0, "yd": 0, "rst_at": 3, "expect": None},
]

CONTROLS = [
    {"name": "wrong-nand", "file": "fabric", "find": "t_val <= ~(a_val & b_val);",
     "replace": "t_val <= (a_val | b_val);"},
    {"name": "omitted-duplication", "file": "fabric", "find": "c_have <= 1; c_val <= t_val;",
     "replace": "c_have <= 0; c_val <= t_val;"},
    {"name": "changed-adjacency", "file": "fabric", "find": "d_val <= t_val;",
     "replace": "d_val <= a_val;"},
    {"name": "premature-output", "file": "fabric", "find": "t_have <= 1; t_val <= ~(a_val & b_val);",
     "replace": "t_have <= 1; t_val <= ~(a_val & b_val); out_bit <= ~(a_val & b_val); out_valid <= 1;"},
    {"name": "duplicate-output", "file": "fabric", "find": "s_have <= 0;\n        a_have <= 0;",
     "replace": "a_have <= 0;"},
    {"name": "dropped-input", "file": "fabric", "find": "end else if (!b_have && y_valid) begin",
     "replace": "end else if (1'b0) begin"},
    {"name": "stale-after-reset", "file": "fabric", "scenario": 6,
     "find": "a_have <= 0; b_have <= 0; t_have <= 0; c_have <= 0; d_have <= 0; s_have <= 0;",
     "replace": "a_have <= 0; b_have <= 0; c_have <= 0; d_have <= 0; s_have <= 0;"},
    {"name": "dishonest-display", "file": "tb", "find": "dut.a_have, dut.a_val",
     "replace": "1'b1, 1'b1"},
    {"name": "swapped-priority", "file": "fabric",
     "find": """      if (!a_have && x_valid) begin
        a_have <= 1; a_val <= x_in;              // input arrival into channel a
      end else if (!b_have && y_valid) begin
        b_have <= 1; b_val <= y_in;              // input arrival into channel b""",
     "replace": """      if (!b_have && y_valid) begin
        b_have <= 1; b_val <= y_in;              // input arrival into channel b
      end else if (!a_have && x_valid) begin
        a_have <= 1; a_val <= x_in;              // input arrival into channel a"""}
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


def classify(before, after):
    if after["a"][0] == "1" and before["a"][0] == "0":
        return "load-a"
    if after["b"][0] == "1" and before["b"][0] == "0":
        return "load-b"
    if after["t"][0] == "1" and before["t"][0] == "0":
        return "nand"
    if after["c"][0] == "1" and before["c"][0] == "0":
        return "dup"
    if after["s"][0] == "1" and before["s"][0] == "0":
        return "join"
    if after["out"][0] == "1" and before["out"][0] == "0":
        return "publish"
    return "idle"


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
        if scenario_reset and cycle >= scenario_reset + 3:
            # After the reset edge, every occupancy bit must be clear.
            for name in ("a", "b", "t", "c", "d", "s"):
                if recorded[name][0] != "0":
                    problems.append({"cycle": cycle, "field": name,
                                     "expected": [0, recorded[name][1]],
                                     "recorded": list(recorded[name])})
            state = initial()
        if not (scenario_reset and cycle >= scenario_reset + 3):
            for name, value in recorded.items():
                if "x" in value:
                    continue
                numeric = tuple(int(item) for item in value)
                if numeric != state[name]:
                    problems.append({"cycle": cycle, "field": name,
                                     "expected": state[name], "recorded": numeric})
        state = step(state, x_in, x_valid, y_in, y_valid, rst)
    outputs = [int(groups[17]) for groups in rows if groups[18] == "1"]
    commits = []
    for first, second in zip(rows, rows[1:]):
        before = {"a": first[5:7], "b": first[7:9], "t": first[9:11],
                  "c": first[11:13], "d": first[13:15], "s": first[15:17],
                  "out": (first[18], first[17])}
        after = {"a": second[5:7], "b": second[7:9], "t": second[9:11],
                 "c": second[11:13], "d": second[13:15], "s": second[15:17],
                 "out": (second[18], second[17])}
        if "x" in "".join(before[k][0] for k in before):
            continue
        commits.append(classify(before, after))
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
        "commits": commits,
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
        expected_commits = scenario.get("commits")
        checked["cover_ok"] = (expected_commits is None
                               or checked["commits"][:len(expected_commits)] == expected_commits)
        checked["name"] = scenario["name"]
        checked["outcome"] = ("pass" if checked["result_ok"] and checked["bound_ok"]
                              and checked["cover_ok"] and not checked["state_problems"] else "fail")
        results.append(checked)

    controls = []
    fabric_source = (root / "fabric.v").read_text()
    tb_source = (root / "tb2.v").read_text()
    for control in CONTROLS:
        source = fabric_source if control["file"] == "fabric" else tb_source
        if source.count(control["find"]) != 1:
            controls.append({"name": control["name"], "outcome": "skipped"})
            continue
        mutated = source.replace(control["find"], control["replace"])
        target = root / (f"mutant-{control['name']}.v" if control["file"] == "fabric"
                         else f"mutant-{control['name']}-tb.v")
        target.write_text(mutated)
        try:
            fabric = target if control["file"] == "fabric" else root / "fabric.v"
            bench = root / "tb2.v" if control["file"] == "fabric" else target
            scenario = SCENARIOS[control.get("scenario", 0)]
            output, error = run_rtl(args.iverilog, args.vvp, fabric, bench, scenario)
            if output is None:
                controls.append({"name": control["name"], "outcome": "tool-failure", "error": error})
                continue
            checked = check_trace(output, scenario["expect"], scenario["rst_at"])
            expected_commits = scenario.get("commits")
            cover_ok = (expected_commits is None
                        or checked["commits"][:len(expected_commits)] == expected_commits)
            problem = checked["state_problems"][0] if checked["state_problems"] else None
            detected = bool(problem) or not checked["result_ok"] or not cover_ok
            controls.append({"name": control["name"], "detected": detected,
                             "reason": problem or ({"outputs": checked["outputs"]} if not checked["result_ok"] else None),
                             "outcome": "pass" if detected else "fail"})
        finally:
            target.unlink(missing_ok=True)

    import hashlib
    def digest(name):
        return hashlib.sha256((root / name).read_bytes()).hexdigest()
    receipt = {
        "schema": 1,
        "issue": 182,
        "sources": {name: digest(name) for name in ("fabric.v", "tb2.v", "reference.py")},
        "tool": subprocess.run([args.iverilog, "-V"], capture_output=True, text=True).stdout.splitlines()[0]
        if subprocess.run([args.iverilog, "-V"], capture_output=True, text=True).returncode == 0 else "unknown",
        "rules": "arbiter priority: load-a, load-b, nand, dup, join, publish, one commit per cycle",
        "parameters": {"clock": "10 ns", "reset_pulse": "12 ns", "bound_cycles": 12},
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

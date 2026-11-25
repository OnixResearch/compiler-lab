#!/usr/bin/env python3
"""Check the belt RTL against a reference model over scripted schedules."""

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from reference import initial, read, step

LINE = re.compile(
    r"cycle (\d+) rst=(\d) in en=(\d) c0=(\d)(\d+) c1=(\d)(\d+) sel=(\d),(\d) \| "
    r"e=([01x]+) \| r0=([01x])([0-9x]+) r1=([01x])([0-9x]+)"
)

SCHEDULES = {
    "fill-overflow": {
        "cycles": [[0, 1, 1, 10 + i, 0, 0, 0, 3] for i in range(9)] + [[0, 0, 0, 0, 0, 0, 0, 7]],
        "width": 8,
    },
    "paired-insert": {
        "cycles": [[0, 1, 1, 21, 1, 22, 0, 1], [0, 0, 0, 0, 0, 0, 0, 0], [0, 1, 0, 0, 1, 23, 1, 0]],
        "width": 8,
    },
    "frozen-and-reset": {
        "cycles": [[0, 1, 1, 31, 0, 0, 0, 0], [0, 0, 1, 32, 1, 33, 0, 0], [1, 1, 1, 34, 0, 0, 1, 1], [0, 1, 1, 35, 0, 0, 1, 1]],
        "width": 8,
    },
    "wide-64": {
        "cycles": [[0, 1, 1, 70000, 1, 80000, 0, 1], [0, 0, 0, 0, 0, 0, 2, 0]],
        "width": 64,
    },
    "cap4-fill": {
        "cycles": [[0, 1, 1, 41, 1, 42, 0, 3], [0, 1, 1, 43, 0, 0, 1, 2],
                   [0, 1, 1, 44, 1, 45, 0, 3], [0, 0, 0, 0, 0, 0, 2, 0]],
        "width": 8, "capacity": 4, "module": "belt4", "tb": "tb4.v",
    },
}

CONTROLS = [
    ("shift-one", "v7 <= v6; v6 <= v5;", "v7 <= v6; v6 <= v6;", "fill-overflow"),
    ("insert-at-tail", "if (insert0) begin v0 <= 1; data0 <= c0_data; end",
     "if (insert0) begin v7 <= 1; data7 <= c0_data; end", "fill-overflow"),
    ("advance-without-completion", "end else if (inserts != 2'd0) begin",
     "end else if (1'b1) begin", "frozen-and-reset"),
    ("reversed-simultaneous", "if (insert0) begin v0 <= 1; data0 <= c0_data; end\n      else begin v0 <= 0; data0 <= data0; end\n      if (insert1) begin\n        if (insert0) begin v1 <= 1; data1 <= c1_data; end",
     "if (insert1) begin v0 <= 1; data0 <= c1_data; end\n      else begin v0 <= 0; data0 <= data0; end\n      if (insert0) begin\n        if (insert1) begin v1 <= 1; data1 <= c0_data; end", "paired-insert"),
    ("off-by-one-read", "assign r0_valid = (r0_sel == 0) ? v0", "assign r0_valid = (r0_sel == 0) ? v1", "fill-overflow"),
    ("stale-after-reset", "v0 <= 0; v1 <= 0; v2 <= 0; v3 <= 0; v4 <= 0; v5 <= 0; v6 <= 0; v7 <= 0;",
     "v1 <= 0; v2 <= 0; v3 <= 0; v4 <= 0; v5 <= 0; v6 <= 0; v7 <= 0;", "frozen-and-reset"),
]


def check(schedule, output, width, capacity=8):
    rows = [LINE.match(line) for line in output.splitlines()]
    rows = [match.groups() for match in rows if match]
    if not rows:
        return [{"problem": "no parsed simulation rows"}]
    state = initial(capacity)
    problems = []
    mask = (1 << width) - 1
    for groups in rows:
        cycle = int(groups[0])
        valid_bits = list(groups[9])
        r0 = groups[10:12]
        r1 = groups[12:14]

        expected_r0 = read(state, int(groups[7]))
        expected_r1 = read(state, int(groups[8]))
        for port, recorded, expected in (("r0", r0, expected_r0), ("r1", r1, expected_r1)):
            if recorded[0] == "x":
                continue
            recorded_valid = int(recorded[0])
            recorded_data = int(recorded[1]) & mask if recorded[1].isdigit() else None
            if recorded_valid != expected[0]:
                problems.append({"cycle": cycle, "port": port, "expected": expected[0],
                                 "recorded": recorded_valid})
            elif expected[0] == 1 and recorded_data != (expected[1] & mask):
                problems.append({"cycle": cycle, "port": port, "expected": expected[1],
                                 "recorded": recorded_data})
        for index in range(len(state["entries"])):
            if valid_bits[index] == "x":
                continue
            if int(valid_bits[index]) != state["entries"][index][0]:
                problems.append({"cycle": cycle, "entry": index, "expected": state["entries"][index][0],
                                 "recorded": int(valid_bits[index])})
        rst_bit, commit, c0v, c0d, c1v, c1d = (int(groups[1]), int(groups[2]), int(groups[3]),
                                               int(groups[4]), int(groups[5]), int(groups[6]))
        state = step(state, commit, (c0v, c0d), (c1v, c1d), rst_bit, capacity)
    return problems


def simulate(iverilog, vvp, source, tb, schedule, width, capacity=8):
    work = Path(tempfile.mkdtemp())
    schedule_file = work / "schedule.txt"
    schedule_file.write_text("\n".join(" ".join(str(item) for item in cycle) for cycle in schedule["cycles"]) + "\n")
    binary = work / "sim.vvp"
    built = subprocess.run([iverilog, "-D", f"WIDTH={width}", "-o", str(binary), str(source), str(tb)],
                           capture_output=True, text=True)
    if built.returncode != 0:
        return None, built.stderr
    done = subprocess.run([vvp, str(binary), f"+schedule={schedule_file}"], capture_output=True, text=True)
    return done.stdout, done.stderr


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--iverilog", default="iverilog")
    parser.add_argument("--vvp", default="vvp")
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    results = {}
    for name, schedule in SCHEDULES.items():
        module = schedule.get("module", "belt")
        bench = schedule.get("tb", "tb.v")
        output, error = simulate(args.iverilog, args.vvp, root / f"{module}.v", root / bench,
                                 schedule, schedule["width"])
        if output is None:
            results[name] = {"outcome": "tool-failure", "error": error[-200:]}
            continue
        problems = check(schedule, output, schedule["width"], schedule.get("capacity", 8))
        results[name] = {"outcome": "pass" if not problems else "fail",
                         "cycles": len(schedule["cycles"]), "problems": problems[:4]}

    controls = {}
    source = (root / "belt.v").read_text()
    for name, find, replace, schedule_name in CONTROLS:
        if source.count(find) != 1:
            controls[name] = "skipped"
            continue
        mutant = root / f"mutant-{name}.v"
        mutant.write_text(source.replace(find, replace))
        schedule = SCHEDULES[schedule_name]
        try:
            output, _ = simulate(args.iverilog, args.vvp, mutant, root / "tb.v",
                                 schedule, schedule["width"])
            detected = output is not None and bool(check(schedule, output, schedule["width"]))
            controls[name] = "detected" if detected else ("compile-failure" if output is None else "missed")
        finally:
            mutant.unlink(missing_ok=True)

    receipt = {
        "schema": 1,
        "issue": 185,
        "component": "belt",
        "widths": [8, 64],
        "schedules": results,
        "controls": controls,
        "outcome": ("pass" if all(item["outcome"] == "pass" for item in results.values())
                    and all(value == "detected" for value in controls.values()) else "fail"),
        "limit": ("Single-clock simulation only. Reads observe the pre-edge state. "
                  "No throughput, timing, or physical claim."),
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "schedules": results, "controls": controls}, indent=2)[:1200])
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

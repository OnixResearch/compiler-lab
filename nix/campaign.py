#!/usr/bin/env python3
"""Run one rotating-seed campaign over several lanes and sizes, and report throughput.

The seed defaults to the UTC date, so each night runs new cases and a rerun of the
same night repeats them. Each lane and size gets its own seed range. The report holds
cases per hour, the failing cases with their retained bundles, and the generator
metrics of the profile. The exit status is 1 when any run fails or stays unverified.
"""
import argparse
import datetime
import json
import pathlib
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent


def failures(out, results):
    return [
        {"seed": result["seed"],
         "bundle": f"{out.name}/failures/case-{index:06}-seed-{result['seed']}",
         "backends": sorted({observation["backend"] for observation in result["observations"]
                             if observation["outcome"] != "pass"})}
        for index, result in enumerate(results) if not result["passed"]
    ]


def lane_evidence(out, requested, process):
    record = {}
    report_path = out / "campaign.json"
    progress_path = out / "campaign-progress.json"
    if report_path.is_file():
        report = json.loads(report_path.read_text())
        completed = report["completed_cases"]
        outcome = report["outcome"]
        record["failure_groups"] = report["failure_groups"]
        record["failures"] = failures(out, report["results"])
        if completed != requested or (process.returncode != 0 and outcome == "pass"):
            outcome = "error"
            record["detail"] = f"Campaign exited {process.returncode} after {completed}/{requested} cases."
    elif progress_path.is_file():
        report = json.loads(progress_path.read_text())
        completed = report["completed_cases"]
        with (out / "campaign-cases.jsonl").open("rb") as stream:
            prefix = (json.loads(stream.readline()) for _ in range(completed))
            record["failures"] = failures(out, prefix)
        outcome = "error"
        record["detail"] = f"No final campaign.json after {completed}/{requested} cases (exit {process.returncode})."
    else:
        record["outcome"] = "error"
        record["detail"] = process.stderr[-4000:]
        return record
    record.update({
        "outcome": outcome,
        "completed_cases": completed,
        "failed_cases": report["failed_cases"],
        "unverified_cases": report["unverified_cases"],
    })
    return record


def run_lane(binary, lane, size, seed, arguments, out):
    command = [str(binary), "run", "--lane", lane, "--generation", arguments.generation,
               "--cases", str(arguments.cases), "--size", str(size), "--seed", str(seed),
               "--timeout-ms", str(arguments.timeout_ms), "--out", str(out)]
    if arguments.compiler_matrix and lane in ("c", "cpp", "native"):
        command.append("--compiler-matrix")
    started = time.monotonic()
    process = subprocess.run(command, capture_output=True, text=True)
    elapsed = time.monotonic() - started
    (out.parent / f"{out.name}.stderr").write_text(process.stderr)
    record = lane_evidence(out, arguments.cases, process)
    record.update(lane=lane, size=size, seed=seed, exit_code=process.returncode,
                  elapsed_seconds=round(elapsed, 3), out=str(out))
    if "completed_cases" in record:
        record["cases_per_hour"] = round(record["completed_cases"] * 3600 / elapsed) if elapsed else None
    return record


def metrics(binary, generation, size, seed):
    process = subprocess.run(
        [str(binary), "generator-metrics", "--generation", generation, "--size", str(size),
         "--cases", "40", "--seed", str(seed)],
        capture_output=True, text=True,
    )
    if process.returncode != 0:
        return {"size": size, "error": process.stderr[-2000:]}
    return {"size": size, **json.loads(process.stdout)["rates"]}


def summary(report):
    lines = [f"# Campaign {report['seed']} ({report['generation']})", "",
             "| Lane | Size | Outcome | Cases | Failed | Unverified | Cases per hour |",
             "|---|---|---|---|---|---|---|"]
    for record in report["runs"]:
        lines.append(f"| {record['lane']} | {record['size']} | {record['outcome']} "
                     f"| {record.get('completed_cases', 0)} "
                     f"| {record.get('failed_cases', 'error')} | {record.get('unverified_cases', '-')} "
                     f"| {record.get('cases_per_hour', '-')} |")
    failures = [(record, failure) for record in report["runs"]
                for failure in record.get("failures", [])]
    lines += ["", f"Non-passing cases: {len(failures)}"]
    for record, failure in failures[:20]:
        lines.append(f"- {record['lane']} size {record['size']} seed {failure['seed']}: "
                     f"{', '.join(failure['backends'])} ({failure['bundle']})")
    if len(failures) > 20:
        lines.append("See report.json for the remaining cases.")
    errors = [record for record in report["runs"] if record["outcome"] == "error"]
    for record in errors:
        lines.append(f"- {record['lane']} size {record['size']}: the campaign stopped with an error")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default=str(ROOT / "target" / "release" / "compiler-lab"))
    parser.add_argument("--seed", type=int,
                        default=int(datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d")))
    parser.add_argument("--lanes", default="clif,rust,c,cpp")
    parser.add_argument("--sizes", default="24,96,256")
    parser.add_argument("--cases", type=int, default=200, help="Cases per lane and size")
    parser.add_argument("--generation", default="scalar-v2")
    parser.add_argument("--compiler-matrix", action="store_true")
    parser.add_argument("--timeout-ms", type=int, default=120000)
    parser.add_argument("--out", required=True)
    arguments = parser.parse_args()
    binary = pathlib.Path(arguments.binary)
    if not binary.is_file():
        raise SystemExit(f"The compiler-lab binary is absent at {binary}")
    out = pathlib.Path(arguments.out).resolve()
    out.mkdir(parents=True, exist_ok=False)
    lanes = arguments.lanes.split(",")
    sizes = [int(size) for size in arguments.sizes.split(",")]
    report = {"schema": 1, "seed": arguments.seed, "generation": arguments.generation,
              "lanes": lanes, "sizes": sizes, "cases_per_run": arguments.cases,
              "compiler_matrix": arguments.compiler_matrix, "runs": [], "metrics": []}
    started = time.monotonic()
    for lane_index, lane in enumerate(lanes):
        for size_index, size in enumerate(sizes):
            # Disjoint seed ranges keep each lane and size on its own cases.
            seed = arguments.seed * 1_000_000 + (lane_index * len(sizes) + size_index) * arguments.cases
            report["runs"].append(run_lane(binary, lane, size, seed, arguments,
                                           out / f"{lane}-size-{size}"))
            (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    for size in sizes:
        report["metrics"].append(metrics(binary, arguments.generation, size, arguments.seed))
    elapsed = time.monotonic() - started
    completed = sum(record.get("completed_cases", 0) for record in report["runs"])
    report["elapsed_seconds"] = round(elapsed, 3)
    report["completed_cases"] = completed
    report["cases_per_hour"] = round(completed * 3600 / elapsed) if elapsed else None
    report["failed_cases"] = sum(record.get("failed_cases", 0) for record in report["runs"])
    report["outcome"] = ("error" if any(record["outcome"] == "error" for record in report["runs"])
                         else "fail" if any(record["outcome"] != "pass" for record in report["runs"])
                         else "pass")
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    (out / "summary.md").write_text(summary(report))
    print((out / "summary.md").read_text())
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

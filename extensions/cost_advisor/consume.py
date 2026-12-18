#!/usr/bin/env python3
"""Compare repeated Wasm costs from schema 1 benchmark evidence."""

import argparse
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import sys


class EvidenceError(ValueError):
    """The evidence cannot support this comparison."""


def require(condition, message):
    if not condition:
        raise EvidenceError(message)


def integer(value, minimum=0):
    return type(value) is int and minimum <= value < 1 << 64


def identity(value, name):
    require(isinstance(value, str) and bool(value.strip()), f"The {name} identity is absent")


def load(path):
    path = Path(path)
    try:
        raw = path.read_bytes()
        require(len(raw) <= 128 * 1024 * 1024, "The report exceeds 128 MiB")
        report = json.loads(raw)
    except (OSError, ValueError) as error:
        raise EvidenceError(f"Cannot read {path}: {error}") from error
    return report, {"path": str(path), "sha256": hashlib.sha256(raw).hexdigest()}


def select(report, backend, seed, size, cache):
    require(isinstance(report, dict) and type(report.get("schema")) is int
            and report["schema"] == 1 and report.get("kind") == "compiler-lab-benchmark",
            "The benchmark schema or family is unsupported")
    require(report.get("outcome") == "pass", "The report did not pass")
    for field in ("commit", "binary_blake3", "dependency_lock_blake3"):
        identity(report.get(field), field)
    require(type(report.get("dirty")) is bool and type(report.get("debug_assertions")) is bool,
            "The source or executable profile identity is absent")
    host = report.get("host")
    require(isinstance(host, dict), "The host identity is absent")
    for field in ("os", "architecture", "cpu", "os_version"):
        identity(host.get(field), field)
    require(integer(host.get("logical_cpus"), 1), "The CPU count is absent")
    tools = report.get("identities")
    require(isinstance(tools, dict), "Tool identities are absent")
    for name in ("cranelift", "wasmtime"):
        tool = tools.get(name)
        require(isinstance(tool, dict) and tool.get("outcome", "pass") == "pass",
                f"The {name} tool is unavailable")
        identity(tool.get("version"), name)
    require(isinstance(tools.get("cargo-lock"), dict)
            and tools["cargo-lock"].get("blake3") == report["dependency_lock_blake3"],
            "The dependency identities differ")
    config = report.get("configuration")
    require(isinstance(config, dict) and integer(config.get("samples"), 2)
            and integer(config.get("warmup"), 1), "The sample configuration is invalid")
    require(isinstance(report.get("rows"), list), "Workload rows are absent")
    require(all(isinstance(row, dict) and row.get("outcome") == "pass"
                for row in report["rows"]), "A workload did not pass")
    for other in report["rows"]:
        raw = other.get("samples")
        require(isinstance(raw, list)
                and len(raw) == config["warmup"] + config["samples"]
                and all(isinstance(sample, dict) and sample.get("outcome") == "pass"
                        and type(sample.get("warmup")) is bool for sample in raw)
                and sum(not sample["warmup"] for sample in raw) == config["samples"],
                "A workload has failed or incomplete samples")
    rows = [row for row in report["rows"] if row.get("backend") == backend
            and row.get("seed") == seed and row.get("size") == size and row.get("cache") == cache]
    require(len(rows) == 1, "The selected workload is absent or duplicated")
    row = rows[0]
    identity(row.get("key"), "row")
    identity(row.get("case_blake3"), "case and inputs")
    require(row.get("group") == "compiler" and row.get("unit") == "wasm_function_invocation",
            "The workload unit is incompatible")
    workload = row.get("repeated_workload")
    require(isinstance(workload, dict) and workload.get("schema") == 1,
            "Repeated-call measurement evidence is absent")
    require(workload.get("invocation_unit") == "one generated(i64,i64) call"
            and workload.get("module_lifetime") == "One new compiled module per sample"
            and workload.get("input_traversal")
            == "Cycle case.inputs in order, starting at index zero per sample",
            "The workload lifetime or invocation unit is incompatible")
    require(workload.get("instance_policy") in ("retained_instance", "repeated_instantiation"),
            "The instance policy is unsupported")
    require(integer(workload.get("input_pairs"), 1) and integer(workload.get("invocations"), 1),
            "The invocation counts are invalid")
    count = workload["invocations"]
    require(count <= 1_000_000 and count % workload["input_pairs"] == 0,
            "Cost conversion needs complete input cycles")
    require(config.get("wasm_invocations") == count
            and config.get("wasm_instance_policy") == workload["instance_policy"],
            "The configuration and workload differ")
    engine_lifetime = ("One new engine per sample" if cache == "cold" else
                       "One engine per worker, shared by warm-up and measured samples")
    require(cache in ("cold", "warm") and workload.get("engine_lifetime") == engine_lifetime,
            "The engine lifetime is incompatible")
    identity(workload.get("source_blake3"), "Wasm source")
    raw = row.get("samples")
    require(isinstance(raw, list) and len(raw) == config["warmup"] + config["samples"],
            "Raw samples are incomplete")
    measured = []
    for index, sample in enumerate(raw):
        require(isinstance(sample, dict) and sample.get("outcome") == "pass",
                "A raw sample did not pass")
        require(sample.get("index") == index and type(sample.get("warmup")) is bool
                and sample["warmup"] == (index < config["warmup"]),
                "Sample order or warm-up identity differs")
        require(sample.get("operations") == count, "The operation count differs")
        for field in ("setup_ns", "compilation_ns", "execution_ns", "evidence_ns", "total_ns"):
            require(integer(sample.get(field)), f"The {field} measurement is invalid")
        require(integer(sample.get("phase_resolution_ns"), 1), "The timer resolution is absent")
        identity(sample.get("result_blake3"), "runtime result")
        timing = sample.get("repeated_timing")
        require(isinstance(timing, dict) and timing.get("invocations") == count,
                "Repeated-call timing is incomplete")
        instances = 1 if workload["instance_policy"] == "retained_instance" else count
        require(timing.get("instances") == instances, "The instance count differs")
        require(integer(timing.get("engine_preparation_ns"))
                and integer(timing.get("instantiation_ns")), "Setup timing is incomplete")
        require(sample["setup_ns"] == timing["engine_preparation_ns"] + timing["instantiation_ns"],
                "The setup measurements disagree")
        require(sample["total_ns"] == sum(sample[field] for field in
                ("setup_ns", "compilation_ns", "execution_ns", "evidence_ns")),
                "The phase measurements disagree with the observed total")
        if cache == "warm" and index > 0:
            require(timing["engine_preparation_ns"] == 0, "The retained engine identity differs")
        if not sample["warmup"]:
            measured.append(sample)
    require(len({sample["result_blake3"] for sample in raw}) == 1,
            "Runtime result identities differ")
    return row, measured


def compatible(left, right, left_row, right_row, different_count=False):
    for field in ("host", "commit", "dirty", "binary_blake3", "debug_assertions",
                  "dependency_lock_blake3"):
        require(left[field] == right[field], f"The {field} identities differ")
    for name in ("cranelift", "wasmtime", "cargo-lock"):
        require(left["identities"][name] == right["identities"][name],
                f"The {name} tool identities differ")
    before = dict(left["configuration"])
    after = dict(right["configuration"])
    if different_count:
        before.pop("wasm_invocations", None)
        after.pop("wasm_invocations", None)
    require(before == after, "The benchmark configurations differ")
    for field in ("case_blake3", "unit", "seed", "size", "cache", "cache_boundary"):
        require(left_row.get(field) == right_row.get(field), f"The {field} workload identities differ")
    before = dict(left_row["repeated_workload"])
    after = dict(right_row["repeated_workload"])
    if different_count:
        before.pop("invocations", None)
        after.pop("invocations", None)
    require(before == after, "The repeated workload identities differ")
    require(left_row["samples"][0]["result_blake3"] == right_row["samples"][0]["result_blake3"],
            "The runtime result identities differ")


def lines(row, samples):
    count = row["repeated_workload"]["invocations"]
    retained = row["repeated_workload"]["instance_policy"] == "retained_instance"
    result = []
    for sample in samples:
        timing = sample["repeated_timing"]
        fixed = sample["compilation_ns"] + timing["engine_preparation_ns"]
        variable = sample["execution_ns"] + sample["evidence_ns"]
        if retained:
            fixed += timing["instantiation_ns"]
        else:
            variable += timing["instantiation_ns"]
        result.append((Fraction(fixed), Fraction(variable, count)))
    return result


def interval(models, count):
    values = [fixed + rate * count for fixed, rate in models]
    return min(values), max(values)


def bounds(values):
    return {"minimum_ns": str(min(values)), "maximum_ns": str(max(values))}


def crossover(left, right):
    points = []
    parallel = 0
    for a, b in left:
        for c, d in right:
            if b == d:
                parallel += 1
            else:
                point = (c - a) / (b - d)
                if point > 0:
                    points.append(point)
    if not points:
        return {"status": "no_positive_crossover", "range_invocations": None,
                "parallel_sample_pairs": parallel, "positive_sample_pairs": 0,
                "total_sample_pairs": len(left) * len(right)}
    complete = len(points) == len(left) * len(right)
    return {"status": "sample_crossover_range" if complete else "uncertain_crossover",
            "range_invocations": {"minimum": str(min(points)), "maximum": str(max(points))},
            "parallel_sample_pairs": parallel, "positive_sample_pairs": len(points),
            "total_sample_pairs": len(left) * len(right)}


def compare(cranelift, winch, observed_cranelift, observed_winch, seed, size, cache, invocations):
    row_c, samples_c = select(cranelift, "wasm-cranelift", seed, size, cache)
    row_w, samples_w = select(winch, "wasm-winch", seed, size, cache)
    compatible(cranelift, winch, row_c, row_w)
    require(integer(invocations, 1) and invocations % row_c["repeated_workload"]["input_pairs"] == 0,
            "The requested lifetime needs complete input cycles")
    models = {"cranelift": lines(row_c, samples_c), "winch": lines(row_w, samples_w)}
    result = {
        "schema": 1, "kind": "compiler-lab-cost-comparison", "unit": "nanoseconds",
        "invocations": invocations, "workload": row_c["repeated_workload"],
        "case_blake3": row_c["case_blake3"], "host": cranelift["host"],
        "compiler_engine_identities": cranelift["identities"],
        "source_identity": {key: cranelift[key] for key in
                            ("commit", "dirty", "binary_blake3", "dependency_lock_blake3", "debug_assertions")},
        "configuration": cranelift["configuration"], "cache": cache,
        "uncertainty": "Raw sample envelopes are not confidence intervals. Costs outside the measured counts need the stated linear reuse assumptions.",
        "overhead_treatment": "No assumed overhead is subtracted. Measured evidence overhead scales per call in this model. Actual totals retain all measured overhead.",
        "reuse_assumptions": "Compile one module per lifetime. Use the measured engine and instance policies. Repeat complete input cycles. Scale execution and evidence costs linearly.",
        "cache_boundary": "Cache scenarios do not clear physical disk caches and do not represent every production service.",
        "crossover": crossover(models["cranelift"], models["winch"]),
        "backends": {}, "recommendation": None, "status": "observed_evidence_absent",
    }
    model_supported = observed_cranelift is not None and observed_winch is not None
    observed_rows = {}
    if model_supported:
        for name, report, reference, reference_row in (
                ("cranelift", observed_cranelift, cranelift, row_c),
                ("winch", observed_winch, winch, row_w)):
            observed_row, observed_samples = select(report, f"wasm-{name}", seed, size, cache)
            compatible(reference, report, reference_row, observed_row, different_count=True)
            observed_count = observed_row["repeated_workload"]["invocations"]
            require(observed_count != row_c["repeated_workload"]["invocations"],
                    "The observed experiment needs a different invocation count")
            observed_rows[name] = (observed_row, observed_samples, observed_count)
    for name, row, samples in (("cranelift", row_c, samples_c), ("winch", row_w, samples_w)):
        prediction = interval(models[name], invocations)
        item = {"row_key": row["key"], "raw_samples": samples,
                "model_samples": [{"fixed_ns": str(fixed), "per_invocation_ns": str(rate)}
                                  for fixed, rate in models[name]],
                "predicted_total": bounds(prediction),
                "calibration_observed_total": bounds([sample["total_ns"] for sample in samples])}
        if name in observed_rows:
            observed_row, observed_samples, count = observed_rows[name]
            low, high = interval(models[name], count)
            actual = [sample["total_ns"] for sample in observed_samples]
            overlaps = min(actual) <= high and max(actual) >= low
            model_supported = model_supported and overlaps
            item["model_check"] = {
                "invocations": count, "row_key": observed_row["key"], "raw_samples": observed_samples,
                "predicted_total": bounds([low, high]), "observed_total": bounds(actual),
                "observed_minus_model_range_ns": [str(min(actual) - high), str(max(actual) - low)],
                "sample_envelopes_overlap": overlaps,
            }
        result["backends"][name] = item
    if observed_rows:
        result["status"] = "model_supported" if model_supported else "model_not_supported"
    if model_supported:
        c_low, c_high = interval(models["cranelift"], invocations)
        w_low, w_high = interval(models["winch"], invocations)
        if c_high < w_low:
            result["recommendation"] = "cranelift"
        elif w_high < c_low:
            result["recommendation"] = "winch"
        else:
            result["status"] = "cost_ranges_overlap"
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("compare")
    command.add_argument("--cranelift-report", type=Path, required=True)
    command.add_argument("--winch-report", type=Path)
    command.add_argument("--observed-report", type=Path)
    command.add_argument("--observed-winch-report", type=Path)
    command.add_argument("--seed", type=int, required=True)
    command.add_argument("--size", type=int, required=True)
    command.add_argument("--cache", choices=["cold", "warm"], required=True)
    command.add_argument("--invocations", type=int, required=True)
    command.add_argument("--out", type=Path)
    args = parser.parse_args()
    evidence = {}
    try:
        left, evidence["cranelift"] = load(args.cranelift_report)
        right, evidence["winch"] = load(args.winch_report or args.cranelift_report)
        require(args.observed_report is not None or args.observed_winch_report is None,
                "The observed Winch report needs an observed Cranelift report")
        observed_c = observed_w = None
        if args.observed_report:
            observed_c, evidence["observed_cranelift"] = load(args.observed_report)
            observed_w, evidence["observed_winch"] = load(args.observed_winch_report or args.observed_report)
        result = compare(left, right, observed_c, observed_w,
                         args.seed, args.size, args.cache, args.invocations)
        status = 0
    except (EvidenceError, OSError, KeyError, TypeError, ZeroDivisionError) as error:
        result = {"schema": 1, "kind": "compiler-lab-cost-comparison", "status": "rejected",
                  "recommendation": None, "reasons": [str(error)]}
        status = 2
    result["evidence"] = evidence
    text = json.dumps(result, indent=2, sort_keys=True) + "\n"
    if args.out:
        args.out.write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return status


if __name__ == "__main__":
    raise SystemExit(main())

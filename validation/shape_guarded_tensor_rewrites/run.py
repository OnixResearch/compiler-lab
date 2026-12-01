#!/usr/bin/env python3
"""Check tensor rewrites and retain their evidence. Run with --out NEW_DIRECTORY."""

import argparse
from dataclasses import asdict, replace
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

if __package__:
    from . import experiment as exp
else:
    import experiment as exp
from extensions.integer_matmul import model, reference

CORPUS = ROOT / "extensions/integer_matmul/corpus.json"
FLAGS = ("-std=c11", "-O2", "-Wall", "-Wextra", "-Werror")
TIMEOUT = 30
EDGE = (0, 1, 0xffffffff, 0x80000000, 0x7fffffff, 2, 0xfffffffe, 0x55555555, 0xaaaaaaaa)


def fixture(rule, m=2, n=4, k=3, seed=0, max_stride=False):
    a = exp.Layout("A", (m, k), (64 if max_stride else k + 2, 1))
    b = exp.Layout("B", (k, n), (64 if max_stride else n + 2, 1))
    rows, cols = (n, m) if rule == exp.PRODUCT else (m, k)
    out = exp.Layout("C", (rows, cols), (64 if max_stride else cols + 3, 1))

    def words(layout, skew):
        values = [reference.SENTINEL] * layout.words
        for row, col in exp.cells(layout):
            values[layout.offset(row, col)] = EDGE[(seed + skew + row * (col + 3) + col * (skew + 1)) % len(EDGE)]
        return tuple(values)

    return exp.Case(rule, a, b, out, 64 if max_stride else n + 1, words(a, 0), words(b, 2))


def native_source(admission, plan):
    """Emit a checked schedule as C11 with one store per scheduled write."""
    case = admission.case
    active = {view.owner for stage in plan for view in (stage.dst, stage.left, stage.right) if view is not None}
    buffers = {owner: f"buffer_{index}" for index, owner in enumerate(admission.storage) if owner in active}
    symbols = ["#include <stdint.h>", "#include <stdio.h>", "", "int main(void) {"]
    for owner, symbol in buffers.items():
        symbols.append(f"    uint32_t {symbol}[{admission.storage[owner].words}];")
    for layout in (case.a, case.b):
        if layout.owner in active:
            symbol = buffers[layout.owner]
            symbols.append(f"    if (fread({symbol}, sizeof(uint32_t), {layout.words}, stdin) != {layout.words}) return 1;")
    out = buffers[case.out.owner]
    symbols.append(f"    for (size_t i = 0; i < {case.out.words}; ++i) {out}[i] = UINT32_C(0x{reference.SENTINEL:08x});")

    def cell(view, row, col):
        step_row, step_col = view.strides
        return f"{buffers[view.owner]}[({row}) * {step_row} + ({col}) * {step_col}]"

    for stage in plan:
        rows, cols = stage.dst.shape
        symbols.extend([f"    for (size_t i = 0; i < {rows}; ++i) {{",
                        f"        for (size_t j = 0; j < {cols}; ++j) {{"])
        dst = cell(stage.dst, "i", "j")
        if stage.right is None:
            symbols.append(f"            {dst} = {cell(stage.left, 'i', 'j')};")
        else:
            terms = ", ".join(map(str, stage.terms))
            left, right = cell(stage.left, "i", "k"), cell(stage.right, "k", "j")
            symbols.extend([f"            static const size_t terms[] = {{{terms}}};",
                            "            uint32_t acc = 0;",
                            f"            for (size_t t = 0; t < {len(stage.terms)}; ++t) {{",
                            "                size_t k = terms[t];",
                            f"                acc = (uint32_t)((uint64_t)acc + (uint64_t){left} * {right});",
                            "            }", f"            {dst} = acc;"])
        symbols.extend(["        }", "    }"])
    symbols.extend([f"    if (fwrite({out}, sizeof(uint32_t), {case.out.words}, stdout) != {case.out.words}) return 2;",
                    "    return fflush(stdout) != 0;", "}", ""])
    return "\n".join(symbols)


def command(args, failure, data=None):
    try:
        result = subprocess.run(args, input=data, capture_output=True, timeout=TIMEOUT, check=False)
    except subprocess.TimeoutExpired as error:
        raise exp.Refusal("timeout", failure, "The native command reached its deadline.") from error
    except OSError as error:
        raise exp.Refusal("unavailable", failure, str(error)) from error
    exp.require(result.returncode == 0, "execution_failure", failure,
                f"Exit {result.returncode}: {result.stderr[:4096].decode(errors='replace')}")
    return result.stdout


def native_output(admission, plan, expected, compiler, path):
    path.write_text(native_source(admission, plan), encoding="utf-8")
    exp.require(compiler is not None, "unavailable", "compiler", "A native C11 compiler is required.")
    case = admission.case
    values = (*case.a_words, *case.b_words) if case.rule == exp.PRODUCT else tuple(case.a_words)
    with tempfile.TemporaryDirectory() as temporary:
        binary = Path(temporary) / "tensor-plan"
        command([compiler, *FLAGS, path, "-o", binary], "native_build")
        raw = command([binary], "native_run", struct.pack(f"={len(values)}I", *values))
    exp.require(len(raw) == case.out.words * 4, "numerical_mismatch", "output_length", "Native output length differs.")
    actual = list(struct.unpack(f"={case.out.words}I", raw))
    exp.check_output(case.out, actual, expected, "Native")
    return actual


def failure(error, stage):
    return {"outcome": error.outcome, "reason": getattr(error, "reason", "matrix_contract"),
            "detail": str(error), "stage": stage}


def evidence(admission):
    return {"matrix_contract": admission.contract, "limits": admission.limits,
            "source_graph": asdict(admission.source), "extracted_graph": asdict(admission.extracted),
            "output_binding": asdict(admission.case.out),
            "physical_words": {owner: layout.words for owner, layout in admission.storage.items()}}


def run_case(case, compiler, directory):
    record = {"request": asdict(case), "admitted_rules": []}
    stage = "guards"
    try:
        admission = exp.admit(case)
        record["guards"] = evidence(admission)
        expected = exp.wide_output(admission)
        record["reference_output"] = expected
        observations, costs = {}, {}
        record["plans"] = observations
        for name, plan in (("identity", admission.identity), ("rewrite", admission.rewrite)):
            observations[name] = observation = {"schedule": [asdict(item) for item in plan]}
            stage = f"{name}_schedule"
            checked = exp.check_plan(admission, plan, expected)
            costs[name] = checked.pop("cost")
            observation["interpreter"] = checked
            stage = f"{name}_native"
            path = directory / f"{name}.c"
            observation["native_source"] = str(path.relative_to(directory.parent))
            observation["native_output"] = native_output(admission, plan, expected, compiler, path)
            observation["outcome"] = "valid"
        record["admitted_rules"].append(case.rule)
        record["outcome"] = "valid"
        record["cost"] = {**costs, "comparison": exp.compare_cost(costs["identity"], costs["rewrite"])}
    except model.ModelError as error:
        record.update(failure(error, stage))
    return record


def controls(case):
    """Return the actual mutations and their required specific outcomes."""
    return (
        ("wrong-transpose-map", case, None, {"left": replace(case.b.transpose(), strides=(0, case.b.strides[0]))},
         "invalid", "wrong_map"),
        ("padding-write", case, None, {"dst": replace(case.out, strides=(case.out.strides[0], 2))},
         "invalid", "padding_write"),
        ("incomplete-dot", case, None, {"terms": (0, 0, 2)}, "invalid", "incomplete_dot"),
        ("inner-dimension", replace(case, b=replace(case.b, shape=(2, 4))), None, None, "invalid", "inner_dimension"),
        ("output-shape", replace(case, out=replace(case.out, shape=(2, 4))), None, None, "invalid", "output_shape"),
        ("floating-point", replace(case, a=replace(case.a, dtype="f32")), None, None, "unsupported", "element_type"),
        ("output-alias", replace(case, out=replace(case.out, owner=case.a.owner)), None, None, "unsupported", "owner_alias"),
        ("input-alias", replace(case, b=replace(case.b, owner=case.a.owner)), None, None, "unsupported", "owner_alias"),
        ("overlapping-stride", replace(case, a=replace(case.a, strides=(2, 1))), None, None, "invalid", "stride_overlap"),
        ("stride-limit", replace(case, out=replace(case.out, strides=(65, 1))), None, None, "unsupported", "stride_limit"),
        ("dimension-limit", replace(case, a=replace(case.a, shape=(17, 3))), None, None,
         "unsupported", "dimension_limit"),
        ("node-limit", case, {"max_nodes": 1}, None, "exhausted", "node_limit"),
        ("step-limit", case, {"max_steps": 1}, None, "exhausted", "step_limit"),
    )


def run_control(case, limits, mutation, outcome, reason):
    record = {"request": asdict(case), "limits": limits, "admitted_rules": [],
              "expected": {"outcome": outcome, "reason": reason}}
    stage = "guards"
    try:
        admission = exp.admit(case, limits)
        record["guards"] = evidence(admission)
        stage = "rewrite_schedule"
        plan = (replace(admission.rewrite[0], **mutation),) if mutation is not None else admission.rewrite
        record["schedule"] = [asdict(item) for item in plan]
        exp.check_plan(admission, plan, exp.wide_output(admission))
        record["outcome"] = "unexpected_pass"
    except model.ModelError as error:
        record.update(failure(error, stage))
    record["matched"] = record["outcome"] == outcome and record.get("reason") == reason
    return record


def run(out, compiler):
    corpus = json.loads(CORPUS.read_text(encoding="utf-8"))
    rectangle = fixture(exp.PRODUCT)
    cases = {"padded-2x3-by-3x4": rectangle,
             "double-transpose-padded": fixture(exp.DOUBLE),
             "double-transpose-boundary": fixture(exp.DOUBLE, 16, 16, 16, max_stride=True),
             "stride-boundary": fixture(exp.PRODUCT, 16, 16, 16, max_stride=True)}
    cases.update({row["id"]: fixture(exp.PRODUCT, row["m"], row["n"], row["k"], row["seed"]) for row in corpus["cases"]})
    checked = {}
    for name, case in cases.items():
        directory = out / name
        directory.mkdir()
        checked[name] = run_case(case, compiler, directory)
    refused = {name: run_control(*args) for name, *args in controls(rectangle)}
    passed = all(row["outcome"] == "valid" for row in checked.values()) and all(row["matched"] for row in refused.values())
    return {"schema": 1, "profile": model.PROFILE, "outcome": "valid" if passed else "failed",
            "native": {"compiler": compiler, "flags": FLAGS, "timeout_seconds": TIMEOUT},
            "cost_policy": {"copy_bytes": "Bytes moved by copy stages, counted once per word.",
                            "scratch_bytes": "Physical scratch capacity, including padding.",
                            "comparison": "Componentwise counts against identity, not hardware measurements."},
            "cases": checked, "controls": refused}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="New directory for report.json and native source")
    parser.add_argument("--cc", default="cc", help="Native C11 compiler (default: cc)")
    args = parser.parse_args()
    try:
        args.out.mkdir(parents=True)
    except OSError as error:
        parser.error(str(error))
    report = run(args.out, shutil.which(args.cc))
    (args.out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"{report['outcome']}: {args.out / 'report.json'}")
    return 0 if report["outcome"] == "valid" else 1


if __name__ == "__main__":
    sys.exit(main())

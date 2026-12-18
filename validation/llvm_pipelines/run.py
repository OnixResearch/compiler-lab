#!/usr/bin/env python3
"""Run frozen LLVM pass pipelines and submit each pair."""

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import time
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from validation.llvm_pipelines.function_extent import measure_object

SCHEMA = "compiler-lab.llvm-pipelines-receipt/v1"
ROOT = Path(__file__).resolve().parent.parent.parent
TRIPLE = "x86_64-unknown-linux-gnu"
DATA_LAYOUT = (
    "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
)
OBJECT_FLAGS = (f"-mtriple={TRIPLE}", "-filetype=obj")
PIPELINES = [
    ("identity", None),
    ("default-o2", "default<O2>"),
    ("mem2reg-instcombine", "mem2reg,instcombine"),
    ("simplifycfg-instcombine", "simplifycfg,instcombine"),
]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(command, timeout, cwd=None):
    return subprocess.run(
        command,
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )


def request_for(source, target, control=None, entry="add"):
    source_path = Path(source)
    target_path = Path(target)
    return {
        "schema": 1,
        "kind": "compiler-lab-llvm-pair-request",
        "source_module": {
            "path": str(source_path),
            "entry": entry,
            "triple": TRIPLE,
            "data_layout": DATA_LAYOUT,
        },
        "target_module": {
            "path": str(target_path),
            "entry": entry,
            "triple": TRIPLE,
            "data_layout": DATA_LAYOUT,
        },
        "relation": "equivalence",
        "direction": "both",
        "triples": {"source": TRIPLE, "target": TRIPLE},
        "data_layouts": {"source": DATA_LAYOUT, "target": DATA_LAYOUT},
        "arguments": ["i64", "i64"],
        "result": "i64",
        "calling_convention": "ccc",
        "attributes": [],
        "input_domain": "all-u64-pairs",
        "poison_policy": "exclude",
        "permitted_externals": [],
        "control": control,
    }


def uses_work_tree(reference, work):
    try:
        work_stat = work.stat()
    except FileNotFoundError:
        return False
    # Cleanup can remove a link on the reference path even if its target is outside work.
    pending = [reference]
    seen = set()
    while pending:
        path = pending.pop()
        for entry in (path, *path.parents):
            if entry in seen:
                break
            seen.add(entry)
            if os.path.samestat(entry.stat(), work_stat):
                return True
            if entry.is_symlink():
                pending.append(entry.parent / entry.readlink())
    return False


def load_reference(reference, out, work):
    # r[impl pipeline_replay.reference]
    reference = Path(reference).absolute()
    try:
        target = reference.resolve(strict=True)
        if target == out.resolve() or (out.exists() and out.samefile(target)):
            raise ValueError(f"{out} identifies the replay reference. Select a distinct --out.")
        if uses_work_tree(reference, work):
            raise ValueError(f"Keep --replay outside the work directory {work}.")
        saved = json.loads(target.read_bytes())
        if not isinstance(saved, dict):
            raise ValueError("Expected a JSON receipt object.")
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(f"Cannot use --replay {reference}: {error}")
    return saved


def llvm_identity(program, timeout):
    path = shutil.which(str(program))
    if path is None:
        return {"status": "unavailable", "detail": f"No executable: {program}"}
    path = Path(path).absolute()
    try:
        result = run([path, "--version"], timeout)
        version = next((line.strip() for line in result.stdout.splitlines() if "LLVM version " in line), None)
        if result.returncode or not version:
            return {"status": "unavailable", "path": str(path), "detail": "No LLVM version"}
        return {"path": str(path), "version": version, "sha256": digest(path)}
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"status": "unavailable", "path": str(path), "detail": str(error)}


def measurement_profile(args):
    opt = llvm_identity(args.opt, args.timeout)
    llc = llvm_identity(args.llc, args.timeout)
    reader = args.llvm_readobj or Path(llc.get("path", "llc")).with_name("llvm-readobj")
    settings = {"target": TRIPLE, "data_layout": DATA_LAYOUT, "opt": opt, "opt_flags": ["-S"],
                "llc": llc, "llc_flags": list(OBJECT_FLAGS)}
    key = None
    if "sha256" in opt and "sha256" in llc:
        key = hashlib.sha256(json.dumps(settings, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    return {"schema": "compiler-lab.llvm-function-bytes/v1", "settings": settings, "profile_sha256": key,
            "reader": llvm_identity(reader, args.timeout), "fixtures": {}}


def compare_extent(baseline, candidate):
    # r[impl function_bytes.comparison]
    if baseline["status"] != "measured" or candidate["status"] != "measured":
        return {"status": "unavailable", "detail": "Both objects need a measured function"}
    if (baseline["entry"] != candidate["entry"] or not baseline.get("profile_sha256")
            or baseline["profile_sha256"] != candidate.get("profile_sha256")):
        return {"status": "unavailable", "detail": "The entry or code generation settings do not match"}
    return {"status": "compared",
            "same_object_size": baseline["object_bytes"] == candidate["object_bytes"],
            "same_section_size": baseline["section"]["bytes"] == candidate["section"]["bytes"],
            "same_function_size": baseline["function"]["bytes"] == candidate["function"]["bytes"],
            "same_function_sha256": baseline["function"]["sha256"] == candidate["function"]["sha256"]}


def emit_objects(args, source, entry, ir_dir, work, prefix, profile):
    sizes, rows = {}, {}
    reader = profile["reader"]
    for name, passes in PIPELINES:
        ir = ir_dir / f"{name}.ll"
        obj = work / f"{prefix}{name}.o"
        result = run([args.llc, *OBJECT_FLAGS, str(ir), "-o", str(obj)], args.timeout)
        if result.returncode or not obj.is_file():
            sizes[name] = {"outcome": "tool-failure", "stderr": result.stderr.strip()[-200:]}
            row = {"status": "unavailable", "entry": entry, "detail": "llc did not emit the object"}
        else:
            path = str(obj.relative_to(ROOT))
            sizes[name] = {"path": path, "bytes": obj.stat().st_size}
            row = measure_object(obj, entry, reader["path"] if "sha256" in reader else None, args.timeout)
            row["path"] = path
        rows[name] = {**row, "pipeline": passes or "identity", "ir_sha256": digest(ir),
                      "profile_sha256": profile["profile_sha256"]}
    profile["fixtures"][entry] = {
        "input_sha256": digest(source), "objects": rows,
        "vs_identity": {name: compare_extent(rows["identity"], row) for name, row in rows.items() if name != "identity"},
    }
    return sizes


def replay_checks(reference, fresh):
    # r[impl pipeline_replay.comparison]
    fields = ("schema", "input", "outputs", "pairs", "control", "controls")
    checks = {key: key in reference and reference[key] == fresh[key] for key in fields}

    def without_times(block):
        if isinstance(block, dict):
            return {key: value for key, value in block.items() if key != "times"}
        return block

    checks["held_out"] = ("held_out" in reference
                          and without_times(reference["held_out"]) == without_times(fresh["held_out"]))
    if "function_bytes" in reference:
        checks["function_bytes"] = "function_bytes" in fresh and reference["function_bytes"] == fresh["function_bytes"]
    return checks


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--opt", default="opt")
    parser.add_argument("--llc", default="llc")
    parser.add_argument("--llvm-readobj", help="Object inspector. Default: llvm-readobj beside llc.")
    parser.add_argument("--clang", default="clang")
    parser.add_argument("--compiler-lab", default="target/debug/compiler-lab")
    parser.add_argument("--out", default="validation/llvm_pipelines/receipt.json")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--replay", metavar="RECEIPT", help="Compare with a saved receipt. Use a distinct --out.")
    parser.add_argument("--held-out", action="store_true")
    args = parser.parse_args()
    lane = Path(__file__).resolve().parent
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    work = ROOT / "runs" / "llvm-pipelines"
    previous = load_reference(args.replay, out, work) if args.replay else None
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    if not compiler_lab.is_file():
        sys.exit(f"missing compiler-lab: {compiler_lab}")

    shutil.rmtree(work, ignore_errors=True)
    pair_dir = work / "pair"
    pair_dir.mkdir(parents=True)
    source = lane / "fixtures" / "add.ll"
    shutil.copy(source, pair_dir / "source.ll")
    outputs = {}
    times = {}
    for name, pipeline in PIPELINES:
        target = pair_dir / f"{name}.ll"
        if pipeline is None:
            shutil.copy(source, target)
            outputs[name] = {"pipeline": "identity", "path": str(target.relative_to(ROOT))}
            times[name] = {"opt_seconds": 0.0}
            continue
        started = time.monotonic()
        result = run(
            [args.opt, "-passes=" + pipeline, "-S", str(source), "-o", str(target)],
            args.timeout,
        )
        times[name] = {"opt_seconds": round(time.monotonic() - started, 4)}
        if result.returncode != 0:
            sys.exit(f"opt failed for {name}: {result.stderr.strip()[-300:]}")
        outputs[name] = {
            "pipeline": pipeline,
            "path": str(target.relative_to(ROOT)),
            "sha256": digest(target),
        }

    measurements = measurement_profile(args)
    sizes = emit_objects(args, source, "add", pair_dir, work, "", measurements)

    host = platform.machine()
    runtime = {"host": host, "outcome": "unsupported"}
    if host in ("arm64", "aarch64"):
        runtime_dir = work / "runtime"
        runtime_dir.mkdir(parents=True)
        harness = runtime_dir / "main.c"
        harness.write_text(
            "#include <inttypes.h>\n"
            "#include <stdint.h>\n"
            "#include <stdio.h>\n"
            "extern uint64_t add(uint64_t, uint64_t);\n"
            "int main(void) {\n"
            '    printf("%" PRIu64 "\\n", add(3, 5));\n'
            "    return 0;\n"
            "}\n"
        )
        results = {}
        for name in ("identity", "default-o2", "mem2reg-instcombine", "simplifycfg-instcombine"):
            obj = runtime_dir / f"{name}.o"
            compiled = run(
                [
                    args.llc,
                    "-mtriple=arm64-apple-darwin",
                    "-filetype=obj",
                    str(pair_dir / f"{name}.ll"),
                    "-o",
                    str(obj),
                ],
                args.timeout,
            )
            if compiled.returncode != 0:
                results[name] = {"outcome": "tool-failure"}
                continue
            exe = runtime_dir / name
            linked = run(
                [args.clang, str(harness), str(obj), "-o", str(exe)],
                args.timeout,
            )
            if linked.returncode != 0:
                results[name] = {"outcome": "link-failure"}
                continue
            started = time.monotonic()
            executed = run([str(exe)], args.timeout)
            results[name] = {
                "outcome": "completed" if executed.returncode == 0 else "failed",
                "output": executed.stdout.strip(),
                "seconds": round(time.monotonic() - started, 4),
            }
        runtime = {
            "host": host,
            "target": "arm64-apple-darwin",
            "outcome": "supported",
            "results": results,
        }

    pairs = []
    for name in ("identity", "default-o2", "mem2reg-instcombine", "simplifycfg-instcombine"):
        request = request_for(pair_dir / "source.ll", pair_dir / f"{name}.ll")
        request_path = pair_dir / f"{name}.json"
        request_path.write_text(json.dumps(request, indent=2) + "\n")
        report_dir = work / "reports" / name
        result = run(
            [
                str(compiler_lab),
                "validate",
                "llvm-pair",
                "--request",
                str(request_path),
                "--out",
                str(report_dir),
            ],
            args.timeout,
            cwd=ROOT,
        )
        report_path = report_dir / "report.json"
        report = json.loads(report_path.read_text()) if report_path.is_file() else {}
        pairs.append(
            {
                "name": name,
                "pipeline": outputs[name]["pipeline"],
                "exit": result.returncode,
                "outcome": report.get("outcome"),
                "detail": report.get("detail"),
                "reasons": report.get("reasons"),
                "request": str(request_path.relative_to(ROOT)),
                "target_sha256": digest(pair_dir / f"{name}.ll"),
            }
        )

    held_out = None
    if args.held_out:
        held_dir = work / "held-out"
        held_dir.mkdir(parents=True)
        held_source = lane / "fixtures" / "mul.ll"
        shutil.copy(held_source, held_dir / "source.ll")
        held_outputs = {}
        held_times = {}
        for name, pipeline in PIPELINES:
            target = held_dir / f"{name}.ll"
            if pipeline is None:
                shutil.copy(held_source, target)
                held_outputs[name] = {"pipeline": "identity", "path": str(target.relative_to(ROOT))}
                held_times[name] = {"opt_seconds": 0.0}
                continue
            started = time.monotonic()
            result = run(
                [args.opt, "-passes=" + pipeline, "-S", str(held_source), "-o", str(target)],
                args.timeout,
            )
            held_times[name] = {"opt_seconds": round(time.monotonic() - started, 4)}
            if result.returncode != 0:
                sys.exit(f"held-out opt failed for {name}: {result.stderr.strip()[-300:]}")
            held_outputs[name] = {
                "pipeline": pipeline,
                "path": str(target.relative_to(ROOT)),
                "sha256": digest(target),
            }
        held_sizes = emit_objects(args, held_source, "mul", held_dir, work, "held-", measurements)
        held_pairs = []
        for name in ("identity", "default-o2", "mem2reg-instcombine", "simplifycfg-instcombine"):
            request = request_for(held_dir / "source.ll", held_dir / f"{name}.ll", entry="mul")
            request_path = held_dir / f"{name}.json"
            request_path.write_text(json.dumps(request, indent=2) + "\n")
            report_dir = work / "held-reports" / name
            result = run(
                [
                    str(compiler_lab),
                    "validate",
                    "llvm-pair",
                    "--request",
                    str(request_path),
                    "--out",
                    str(report_dir),
                ],
                args.timeout,
                cwd=ROOT,
            )
            report_path = report_dir / "report.json"
            report = json.loads(report_path.read_text()) if report_path.is_file() else {}
            held_pairs.append(
                {
                    "name": name,
                    "pipeline": held_outputs[name]["pipeline"],
                    "exit": result.returncode,
                    "outcome": report.get("outcome"),
                    "detail": report.get("detail"),
                }
            )
        held_out = {
            "input": {"path": str(held_source.relative_to(ROOT)), "sha256": digest(held_source)},
            "outputs": held_outputs,
            "times": held_times,
            "sizes": held_sizes,
            "pairs": held_pairs,
        }

    sub_target = pair_dir / "sub.ll"
    shutil.copy(lane / "fixtures" / "sub.ll", sub_target)
    control_request = request_for(pair_dir / "source.ll", sub_target, "sub")
    control_path = pair_dir / "sub.json"
    control_path.write_text(json.dumps(control_request, indent=2) + "\n")
    control_dir = work / "reports" / "sub"
    control_result = run(
        [
            str(compiler_lab),
            "validate",
            "llvm-pair",
            "--request",
            str(control_path),
            "--out",
            str(control_dir),
        ],
        args.timeout,
        cwd=ROOT,
    )
    control_report_path = control_dir / "report.json"
    control_report = (
        json.loads(control_report_path.read_text()) if control_report_path.is_file() else {}
    )
    control = {
        "name": "sub",
        "exit": control_result.returncode,
        "outcome": control_report.get("outcome"),
        "detail": control_report.get("detail"),
        "reasons": control_report.get("reasons"),
        "request": str(control_path.relative_to(ROOT)),
    }

    malformed = work / "malformed.ll"
    malformed.write_text("define i64 @add( {\n")
    malformed_result = run(
        [args.opt, "-passes=default<O2>", "-S", str(malformed), "-o", str(work / "bad.ll")],
        args.timeout,
    )
    invalid_pipeline = run(
        [args.opt, "-passes=not-a-pass", "-S", str(source), "-o", str(work / "bad.ll")],
        args.timeout,
    )
    controls = {
        "malformed": "malformed" if malformed_result.returncode != 0 else "accepted",
        "invalid_pipeline": "rejected"
        if invalid_pipeline.returncode != 0
        else "accepted",
        "wrong_target": "disagreement"
        if control["outcome"] in ("fail", "refuted")
        else control["outcome"],
    }

    receipt = {
        "schema": SCHEMA,
        "input": {"path": str(source.relative_to(ROOT)), "sha256": digest(source)},
        "outputs": outputs,
        "times": times,
        "sizes": sizes,
        "function_bytes": measurements,
        "runtime": runtime,
        "held_out": held_out,
        "pairs": pairs,
        "control": control,
        "controls": controls,
        "limits": [
            "This host has no independent LLVM pair checker. The relations stay unproved.",
            "The boundary checks use one two-i64-to-i64 function.",
            "Function sizes and digests cover relocatable x86-64 symbol bytes, not linked behavior or speed.",
            "The pipeline set is small and deterministic.",
        ],
    }
    checks = replay_checks(previous, receipt) if previous is not None else None
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    if checks is not None:
        if "function_bytes" not in checks:
            print("Replay reference contains no function-byte measurements. Only the original replay fields compare.")
        ok = all(checks.values())
        print(f"replay: {ok}, checks={checks}")
        if not ok:
            field = next(key for key, matches in checks.items() if not matches)
            sys.exit(f"replay mismatch: {field}")
    print(
        "LLVM pipelines: "
        + ", ".join(f"{pair['name']}={pair['outcome']}" for pair in pairs)
        + f", control={control['outcome']}, controls={controls}"
    )
    for entry, fixture in measurements["fixtures"].items():
        summary = [f"{name}={row['function']['bytes'] if row['status'] == 'measured' else 'unavailable'}"
                   for name, row in fixture["objects"].items()]
        print(f"{entry} function bytes: " + ", ".join(summary))
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

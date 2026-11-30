#!/usr/bin/env python3
"""Check a native unsigned map at every prefix length and identify its Clang loop remark."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

LANE = Path(__file__).resolve().parent
ROOT = LANE.parents[1]
if __package__ in (None, ""):
    sys.path.insert(0, str(ROOT))
from validation.native_vector_batches.observations import compare_prefixes, encode_inputs
from validation.native_vector_batches.remarks import classify_loop

CASE_HASH = "fbbb2d9ab4c63ec2ba5a4fcd48ef57c6bc6734c21ad8dc382bd73c66fd93db07"
EXPECTED_HASH = "4ca3af3464951767a0b75dfcb0a6bf54ec47200b385a7388019366e29c8eb76c"
LOOP = "    for (size_t i = 0; i < len; ++i) {"
DISABLED = ["-fno-vectorize", "-fno-slp-vectorize"]
REMARK_FLAGS = ["-gline-tables-only", "-fsave-optimization-record=yaml", "-foptimization-record-passes=^loop-vectorize$"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def artifact(work, path):
    return {"path": str(path.relative_to(work)), "sha256": digest(path), "bytes": path.stat().st_size}


def execute(work, report, label, argv, timeout, stdin=None):
    logs = work / "logs"
    logs.mkdir(exist_ok=True)
    stdout, stderr = (logs / f"{label}.{suffix}" for suffix in ("stdout", "stderr"))
    args = [os.fspath(value) for value in argv]
    record = report["commands"][label] = {"argv": args}
    with stdout.open("wb") as output, stderr.open("wb") as errors:
        try:
            with (stdin or Path(os.devnull)).open("rb") as input_file:
                result = subprocess.run(args, cwd=work, stdin=input_file, stdout=output, stderr=errors, timeout=timeout)
            record["exit"] = result.returncode
        except (OSError, subprocess.TimeoutExpired) as error:
            record.update(exit=None, detail=str(error))
    if stdin:
        record["stdin"] = artifact(work, stdin)
    record.update(stdout=artifact(work, stdout), stderr=artifact(work, stderr))
    return record["exit"]


def batch_source(scalar, other_loop=False):
    # Keep the ordinary noinline scalar boundary outside this translation unit.
    boundary = "\nint main(void) {\n"
    signature = "static LAB_NOINLINE uint64_t generated(uint64_t x, uint64_t y) {"
    if scalar.count(boundary) != 1:
        raise ValueError("Unexpected scalar harness boundary")
    kernel = scalar.split(boundary, 1)[0]
    if kernel.count(signature) != 1:
        raise ValueError("Unexpected scalar function signature")
    kernel = kernel.replace(signature, signature.replace("LAB_NOINLINE", "inline"))
    lines = [kernel, "", "void lab_batch(const uint64_t *restrict a, const uint64_t *restrict b,",
             "               uint64_t *restrict out, size_t len) {"]
    if other_loop:
        # Both loops belong to the same file and function. Only the map should vectorize.
        lines.extend(["#pragma clang loop vectorize(disable)", LOOP, "        (void)((const volatile uint64_t *)a)[i];", "    }"])
    lines.extend([LOOP, "        out[i] = generated(a[i], b[i]);", "    }", "}", ""])
    source = "\n".join(lines)
    locations = [(i, line.index("for") + 1) for i, line in enumerate(source.splitlines(), 1) if line == LOOP]
    return source, locations


def campaign(work, report, args):
    def command(label, argv, stdin=None):
        return execute(work, report, label, argv, args.timeout, stdin)

    tools = report["tools"] = {}
    for key, program in (("compiler_lab", args.compiler_lab), ("clang", args.clang)):
        found = shutil.which(str(program))
        if found is None:
            return "unavailable", f"No executable: {program}"
        path = Path(found).absolute()
        tools[key] = {"path": str(path), "sha256": digest(path)}
        if command(key + "-version", [path, "--version"]) != 0:
            return "unverified", f"Cannot identify {key}"
        tools[key]["version"] = (work / "logs" / (key + "-version.stdout")).read_text().strip()
    clang = tools["clang"]["path"]
    if "clang version" not in tools["clang"]["version"].lower() or command("clang-target", [clang, "-print-target-triple"]) != 0:
        return "unavailable", "This profile needs Clang and its target triple"
    target = (work / "logs/clang-target.stdout").read_text().strip()
    if not target or len(target.split()) != 1:
        return "unverified", "Missing Clang target triple"
    report["target"] = target

    bundle = work / "bundle"
    bundle.mkdir()
    case_path = bundle / "case.json"
    expected_path = work / "expected.json"
    shutil.copyfile(LANE / "case.json", case_path)
    shutil.copyfile(LANE / "expected.json", expected_path)
    fixture = report["fixture"] = {"case": artifact(work, case_path), "expected": artifact(work, expected_path)}
    if fixture["case"]["sha256"] != CASE_HASH or fixture["expected"]["sha256"] != EXPECTED_HASH:
        return "unverified", "The case or model words differ from the frozen profile"
    case = json.loads(case_path.read_bytes())
    expected = json.loads(expected_path.read_bytes())
    fixture.update(seed=case["seed"], rows=len(case["inputs"]))
    (bundle / "config.json").write_text(json.dumps({"schema": 1, "lane": "clif", "daemons": [],
                                                 "toolchain": "1.99.0", "timeout_ms": 120000}) + "\n")
    if command("model", [tools["compiler_lab"]["path"], "replay", "bundle", "--out", "model"]) != 0:
        return "unverified", "The scalar case replay failed"
    model_path = work / "model/report.json"
    model = json.loads(model_path.read_bytes())
    fixture["model_report"] = artifact(work, model_path)
    if model.get("passed") is not True or model.get("expected") != expected:
        return "unverified", "The current model does not confirm the frozen words"
    scalar = work / "model/case.c"
    fixture["scalar_source"] = artifact(work, scalar)
    original = scalar.read_text()
    source = work / "batch.c"
    text, [location] = batch_source(original)
    source.write_text(text)
    harness = work / "harness.c"
    shutil.copyfile(LANE / "harness.c", harness)
    inputs = work / "inputs.txt"
    inputs.write_text(encode_inputs(case["inputs"]))
    fixture.update(batch_source=artifact(work, source), harness=artifact(work, harness), inputs=artifact(work, inputs),
                   loop={"file": source.name, "function": "lab_batch", "line": location[0], "column": location[1]})
    common = [clang, "-target", target, "-std=c11", "-fno-lto"]
    if command("harness", [*common, "-O0", "-c", harness.name, "-o", "harness.o"]) != 0:
        return "build-failure", "Clang could not compile the prefix harness"
    fixture["harness_object"] = artifact(work, work / "harness.o")

    def compile_kernel(label, source, options, location):
        obj, record = (work / f"{label}.{suffix}" for suffix in ("o", "yaml"))
        build = {"compile": label + "-compile", "source": artifact(work, source)}
        flags = ["-O3", *options, *REMARK_FLAGS, f"-foptimization-record-file={record.name}"]
        if command(build["compile"], [*common, *flags, "-c", source.name, "-o", obj.name]) != 0 or not obj.is_file():
            return {**build, "status": "build-failure"}
        build["object"] = artifact(work, obj)
        if record.is_file():
            build["record"] = artifact(work, record)
            evidence = classify_loop(record.read_text(), source, work, "lab_batch", *location)
        else:
            evidence = {"status": "unavailable", "detail": "Clang emitted no record file"}
        return {**build, "status": "built", "vectorization": evidence}

    def observe(label, binary, options=()):
        if command(label, [binary, *options], inputs) != 0:
            return {"status": "execution-failure", "command": label}
        return {**compare_prefixes((work / "logs" / (label + ".stdout")).read_text(), expected), "command": label}

    builds = report["builds"] = {}
    for label, options in (("vector", []), ("scalar", DISABLED)):
        build = builds[label] = compile_kernel(label, source, options, location)
        if build["status"] != "built":
            continue
        binary = work / label
        build["link"] = label + "-link"
        if command(build["link"], [*common, "harness.o", build["object"]["path"], "-o", label]) != 0 or not binary.is_file():
            build["status"] = "link-failure"
            continue
        build["binary"] = artifact(work, binary)
        build["semantics"] = observe(label + "-run", binary)
        build["status"] = build["semantics"]["status"]
    for label, build in builds.items():
        if build["status"] != "pass":
            return build["status"], f"{label} build did not establish semantic agreement"

    controls = report["controls"] = {}
    for mode, region, index in (("wrong-last", "written", 8), ("wrong-suffix", "suffix", 9)):
        observed = observe(mode, work / "vector", [mode])
        controls[mode] = observed
        if (observed["status"], observed.get("prefix"), observed.get("index"), observed.get("region")) != ("word-mismatch", 9, index, region):
            return "control-failure", f"The {mode} control did not identify the changed word"

    scalar_record = builds["scalar"]["vectorization"]["status"]
    if scalar_record != "not-recorded":
        return "unverified", f"Scalar control loop evidence: {scalar_record}"
    vector_record = builds["vector"]["vectorization"]["status"]
    if vector_record != "vectorized":
        outcome = "not-vectorized" if vector_record == "not-recorded" else "unverified"
        return outcome, f"Both builds matched the model. Vector loop evidence: {vector_record}"

    alternate = work / "other-loop.c"
    text, [first, second] = batch_source(original, other_loop=True)
    alternate.write_text(text)
    other = controls["other-loop"] = compile_kernel("other-loop", alternate, [], second)
    other.update(disabled_location=list(first), map_location=list(second))
    if other.get("vectorization", {}).get("status") != "vectorized":
        return "control-failure", "No positive record for the second loop in the control"
    wrong = other["at_disabled_loop"] = classify_loop((work / other["record"]["path"]).read_text(), alternate, work, "lab_batch", *first)
    if wrong["status"] != "not-recorded":
        return "control-failure", "The map record did not distinguish the other loop in the same function"
    return "pass", "Both builds matched all prefixes. Only the ordinary O3 build recorded vectorization of the batch loop."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--clang", default="clang")
    parser.add_argument("--compiler-lab", default=str(ROOT / "target/debug/compiler-lab"))
    parser.add_argument("--timeout", type=float, default=120, help="Seconds per command")
    base = ROOT / "runs/native-vector-batches"
    parser.add_argument("--out", type=Path, default=base / "receipt.json")
    args = parser.parse_args()
    if not 0 < args.timeout <= 3600:
        parser.error("--timeout must be positive and at most 3600 seconds")
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="run-", dir=base))
    report = {"schema": "compiler-lab.native-vector-batches/v1", "work": str(work.relative_to(ROOT)), "commands": {}}
    try:
        outcome, detail = campaign(work, report, args)
    except (KeyError, OSError, TypeError, ValueError) as error:
        outcome, detail = "unverified", str(error)
    report.update(outcome=outcome, detail=detail)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    print(f"Native vector batches: {outcome}. {detail}\nReceipt: {args.out}")
    return 0 if outcome == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Run the pinned Fursoy Zbb decoder and execution corpus."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import signal
import shutil
import subprocess
import sys
import time

from reference import expected


ROOT = Path(__file__).resolve().parent
VARIANTS = ("original", "corrected", "swapped-minmax", "unary-prefix")
CHECKER_FILES = ("qualify.py", "reference.py", "corpus.json", "tb.sv", "variants.json", "manifest.json")
ROW_FIELDS = (
    "cycle", "slot", "index", "input_valid", "output_valid", "uop_valid",
    "exception", "exc_cause", "uop_class", "operation", "rd", "rs1", "rs2",
    "use_imm", "imm", "result",
)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def execute(arguments, cwd, timeout):
    started = time.monotonic()
    record = {"arguments": [str(item) for item in arguments], "cwd": str(cwd)}
    try:
        process = subprocess.Popen(
            record["arguments"], cwd=cwd, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, start_new_session=True,
        )
        try:
            stdout, stderr = process.communicate(timeout=timeout)
            status = "success" if process.returncode == 0 else "error"
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            stdout, stderr = process.communicate()
            status = "timeout"
        record.update(status=status, exit_code=process.returncode, stdout=stdout, stderr=stderr)
    except OSError as error:
        record.update(status="harness_error", exit_code=None, stdout="", stderr=str(error))
    record["elapsed_ms"] = round((time.monotonic() - started) * 1000)
    return record


def retain_inputs(out):
    manifest = json.loads((ROOT / "manifest.json").read_text())
    inputs = out / "inputs"
    inventory = []
    for item in manifest["files"]:
        source = ROOT / item["path"]
        if digest(source) != item["sha256"]:
            raise ValueError(f"The pinned source digest differs: {item['path']}")
    paths = [item["path"] for item in manifest["files"]] + list(CHECKER_FILES)
    for relative in paths:
        source = ROOT / relative
        destination = inputs / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        inventory.append({"path": relative, "sha256": digest(destination)})
    return inputs, manifest, inventory


def prepare_stimulus(inputs, out):
    corpus = json.loads((inputs / "corpus.json").read_text())
    cases = corpus["cases"]
    if corpus["schema"] != 1 or corpus["contract"] != "riscv-zbb-rv64-v1" or not cases:
        raise ValueError("The corpus does not declare the bounded Zbb contract.")
    if len({case["id"] for case in cases}) != len(cases):
        raise ValueError("The corpus repeats a case identity.")
    expectations = [expected(case) for case in cases]
    rows = []
    schedule = {}
    cycle = 0
    for mask in (1, 2, 3):
        for index in range(len(cases)):
            indices = (index, (index + len(cases) // 2 + 1) % len(cases))
            values = [str(cycle)]
            for slot, selected in enumerate(indices):
                case = cases[selected]
                valid = (mask >> slot) & 1
                values.extend((
                    str(valid), str(selected), f"{int(case['instruction'], 16):08x}",
                    f"{int(case['a'], 16):016x}", f"{int(case['b'], 16):016x}",
                ))
                schedule[(cycle, slot)] = (selected, valid)
            rows.append(" ".join(values))
            cycle += 1
    path = out / "stimulus.txt"
    path.write_text("\n".join(rows) + "\n", encoding="utf-8")
    return corpus, expectations, schedule, path


def parse_samples(stdout, corpus, expectations, schedule):
    samples = []
    seen = set()
    for line in stdout.splitlines():
        if not line.startswith("ROW "):
            continue
        words = line.split()[1:]
        if len(words) != len(ROW_FIELDS):
            raise ValueError("A simulator row has the wrong number of fields.")
        actual = dict(zip(ROW_FIELDS, words))
        for name in ROW_FIELDS:
            if name not in ("uop_class", "operation", "imm", "result"):
                actual[name] = int(actual[name])
        for name in ("imm", "result"):
            word = actual[name]
            if len(word) != 16 or any(char not in "0123456789abcdef" for char in word):
                raise ValueError(f"A simulator row has an invalid {name} word.")
        for name in ("input_valid", "output_valid", "uop_valid", "exception", "use_imm"):
            if actual[name] not in (0, 1):
                raise ValueError(f"A simulator row has an invalid {name} bit.")
        identity = (actual["cycle"], actual["slot"])
        if identity not in schedule or identity in seen:
            raise ValueError("The simulator repeats or invents a sample identity.")
        seen.add(identity)
        index, valid = schedule[identity]
        if actual["index"] != index:
            raise ValueError("The simulator reports a different corpus index.")
        case = corpus["cases"][index]
        actual["legal"] = not bool(actual["exception"])
        wanted = {"input_valid": valid, "output_valid": valid, "uop_valid": valid}
        if valid:
            wanted.update(expectations[index])
        differences = [
            {"field": key, "expected": value, "actual": actual.get(key)}
            for key, value in wanted.items() if actual.get(key) != value
        ]
        samples.append({
            "case_id": case["id"], "instruction": case["instruction"],
            "a": case["a"], "b": case["b"], "expected": wanted,
            "actual": actual, "differences": differences,
        })
    if seen != set(schedule):
        raise ValueError("The simulator omits a declared sample.")
    return samples


def source_variants(inputs, out):
    document = json.loads((inputs / "variants.json").read_text())
    if document["schema"] != 1:
        raise ValueError("The companion schema is unsupported.")
    original = (inputs / "upstream/fursoy_s1_decode.sv").read_text()
    sources = {"original": original}
    entries = document["variants"]
    if [entry["name"] for entry in entries] != list(VARIANTS):
        raise ValueError("The companion inventory differs from the frozen controls.")
    for entry in entries:
        name = entry["name"]
        source = sources[entry["base"]]
        for edit in entry["edits"]:
            if source.count(edit["old"]) != edit["count"]:
                raise ValueError(f"The companion edit does not match its source: {name}")
            source = source.replace(edit["old"], edit["new"], edit["count"])
        sources[name] = source
        directory = out / "sources" / name
        directory.mkdir(parents=True)
        for filename in ("fursoy_s1_pkg.sv", "fursoy_s1_alu.sv", "LICENSE"):
            shutil.copyfile(inputs / "upstream" / filename, directory / filename)
        if name != "original":
            source = f"// Compiler-lab changed this decoder for the {name} regression control.\n" + source
        (directory / "fursoy_s1_decode.sv").write_text(source, encoding="utf-8")
    return entries


def identify_tools(out, timeout):
    tools = {"python": {
        "path": sys.executable, "version": sys.version,
        "sha256": digest(Path(sys.executable).resolve()), "status": "success",
    }}
    missing = []
    for name in ("verilator", "c++", "make"):
        executable = shutil.which(name)
        if executable is None:
            missing.append(name)
            continue
        path = Path(executable).resolve()
        observation = execute([executable, "--version"], out, timeout)
        tools[name] = {"path": executable, "resolved_path": str(path), "sha256": digest(path), **observation}
    return tools, missing


def observe(entry, inputs, out, corpus, expectations, schedule, stimulus, timeout):
    name = entry["name"]
    directory = out / "sources" / name
    work = out / "candidates" / name
    work.mkdir(parents=True)
    inventory = [
        {"path": path.name, "sha256": digest(path)}
        for path in sorted(directory.iterdir()) if path.is_file()
    ]
    record = {
        "name": name, "expected_sample_outcome": entry["expected_sample_outcome"],
        "source_closure": inventory, "top": "fursoy_zbb_tb", "parameters": {},
        "stimulus_sha256": digest(stimulus), "sample_outcome": "unchecked",
        "formal_equivalence": "not_checked", "outcome": "unverified", "samples": [],
    }
    build = execute([
        shutil.which("verilator"), "--binary", "--timing", "-j", "2", "-Wno-fatal",
        "--top-module", "fursoy_zbb_tb", "--Mdir", work / "build",
        "-MAKEFLAGS", "CXX=" + shlex.quote(shutil.which("c++")),
        f"-I{directory}", directory / "fursoy_s1_pkg.sv",
        directory / "fursoy_s1_decode.sv", directory / "fursoy_s1_alu.sv", inputs / "tb.sv",
    ], work, timeout)
    save(work / "build.json", build)
    if build["status"] != "success":
        record["outcome"] = (
            "timeout" if build["status"] == "timeout" else
            "unsupported" if "%Error-UNSUPPORTED" in build["stderr"] else "harness_error"
        )
        record["detail"] = f"The simulator build ended with {record['outcome']}."
        save(work / "report.json", record)
        return record
    executable = work / "build/Vfursoy_zbb_tb"
    record["executable_sha256"] = digest(executable)
    simulation = execute([executable, "+verilator+quiet", f"+stimulus={stimulus}"], work, timeout)
    save(work / "simulation.json", simulation)
    if simulation["status"] != "success":
        record["outcome"] = "timeout" if simulation["status"] == "timeout" else "harness_error"
        record["detail"] = f"The simulator execution ended with {record['outcome']}."
    else:
        try:
            samples = parse_samples(simulation["stdout"], corpus, expectations, schedule)
        except (ValueError, KeyError) as error:
            record.update(outcome="harness_error", detail=str(error))
        else:
            record["samples"] = samples
            record["mismatches"] = [index for index, sample in enumerate(samples) if sample["differences"]]
            record["sample_outcome"] = "fail" if record["mismatches"] else "pass"
            record["outcome"] = "fail" if record["mismatches"] else "unverified"
            record["detail"] = (
                "The declared instruction corpus disagrees with the independent contract."
                if record["mismatches"] else
                "All declared samples agree. Formal equivalence remains unchecked."
            )
    save(work / "report.json", record)
    return record


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--timeout-seconds", type=int, default=120)
    args = parser.parse_args(argv)
    if args.timeout_seconds <= 0:
        parser.error("The command timeout must exceed zero.")
    out = args.out.resolve()
    if out.exists():
        parser.error("The output path must not exist.")
    out.mkdir(parents=True)
    report = {
        "schema": 1, "kind": "compiler-lab-fursoy-zbb-regression", "outcome": "unverified",
        "claim": "Finite decoder and execution regression controls.",
        "formal_equivalence": {"outcome": "unverified", "detail": "No formal equivalence check runs in this profile."},
        "stimulus_boundary": "Injected fetch entries, not fetched program execution.",
        "candidates": [],
    }
    try:
        inputs, manifest, inventory = retain_inputs(out)
        corpus, expectations, schedule, stimulus = prepare_stimulus(inputs, out)
        entries = source_variants(inputs, out)
        report.update(
            contract=corpus["contract"], provenance=manifest, inputs=inventory,
            stimulus_sha256=digest(stimulus), stimulus_rows=len(schedule) // 2,
            replay_command=[sys.executable, str(inputs / "qualify.py"), "--out", "NEW_OUTPUT_PATH"],
        )
        tools, missing = identify_tools(out, args.timeout_seconds)
        report["tools"] = tools
        report["environment"] = {name: os.environ.get(name) for name in ("PATH", "CXX", "CC", "VERILATOR_ROOT")}
        if missing:
            report.update(outcome="unavailable", detail="The simulator tool closure lacks: " + ", ".join(missing) + ".")
        elif any(tool["status"] != "success" for tool in tools.values()):
            outcome = "timeout" if any(tool["status"] == "timeout" for tool in tools.values()) else "harness_error"
            report.update(outcome=outcome, detail="A tool identity command did not succeed.")
        else:
            for entry in entries:
                candidate = observe(entry, inputs, out, corpus, expectations, schedule, stimulus, args.timeout_seconds)
                report["candidates"].append(candidate)
                print(f"{candidate['name']}: {candidate['outcome']} (samples: {candidate['sample_outcome']})")
            successful = all(
                candidate["sample_outcome"] == candidate["expected_sample_outcome"]
                for candidate in report["candidates"]
            )
            blocked = next(
                (candidate for candidate in report["candidates"] if candidate["sample_outcome"] == "unchecked"),
                None,
            )
            report.update(
                outcome=blocked["outcome"] if blocked else "pass" if successful else "fail",
                detail=blocked["detail"] if blocked else
                "The finite regression controls match their declared outcomes." if successful else
                "A finite regression control differs from its declared outcome.",
            )
    except (OSError, ValueError, KeyError) as error:
        report.update(outcome="harness_error", detail=str(error))
    save(out / "report.json", report)
    print(f"Regression controls: {report['outcome']}")
    print(f"Report: {out / 'report.json'}")
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Run the pinned Fursoy CSR trap corpus and its mutation controls."""

import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from fursoy_runtime import digest, execute, identify_tools, retain_inputs, save
from reference import expected


ROOT = Path(__file__).resolve().parent
CONTRACT = "riscv-priv-traps-rv64-v1"
MAX_CYCLES = 96
VARIANTS = ("original", "corrected", "vectors-sync", "no-interrupt-vector")
CHECKER_FILES = ("qualify.py", "reference.py", "corpus.json", "tb.sv", "variants.json", "manifest.json")
CASE_WORDS = ("pc", "tval", "mtvec", "stvec", "mstatus", "medeleg", "mideleg", "mie", "pending")
TRACE_FIELDS = (
    "index", "cycle", "phase", "instruction", "operand", "priv", "mstatus", "redirect", "target", "flush",
    "mepc", "mcause", "mtval", "sepc", "scause", "stval", "mtvec", "stvec", "mie", "mideleg",
    "illegal", "pending", "irq_pending", "irq_cause", "irq_priv", "decode_exception", "decode_cause",
)
WORD_FIELDS = {
    "operand", "mstatus", "target", "mepc", "mcause", "mtval", "sepc", "scause", "stval",
    "mtvec", "stvec", "mie", "mideleg", "irq_cause",
}
BIT_FIELDS = {"redirect", "flush", "illegal", "pending", "irq_pending", "decode_exception"}
PHASES = {"reset", "csr-issue", "csr-retire", "idle", "mret-issue", "mret-retire", "before", "after"}


def prepare_stimulus(inputs, out):
    corpus = json.loads((inputs / "corpus.json").read_text())
    cases = corpus["cases"]
    if corpus["schema"] != 1 or corpus["contract"] != CONTRACT or not cases:
        raise ValueError("The corpus does not declare the finite trap contract.")
    if len({case["id"] for case in cases}) != len(cases):
        raise ValueError("The corpus repeats a case identity.")
    expectations = [expected(case) for case in cases]
    rows = []
    for index, case in enumerate(cases):
        words = [str(index), str(case["origin_priv"]), str(int(case["kind"] == "interrupt")), str(case["cause"])]
        words.extend(f"{int(case[field], 16):016x}" for field in CASE_WORDS)
        rows.append(" ".join(words))
    path = out / "stimulus.txt"
    path.write_text("\n".join(rows) + "\n", encoding="utf-8")
    return corpus, expectations, path


def parse_traces(stdout, corpus, expectations):
    traces = [[] for _ in corpus["cases"]]
    for line in stdout.splitlines():
        if not line.startswith("TRACE "):
            continue
        words = line.split()[1:]
        if len(words) != len(TRACE_FIELDS):
            raise ValueError("A simulator trace row has the wrong number of fields.")
        row = dict(zip(TRACE_FIELDS, words))
        for field in TRACE_FIELDS:
            if field == "phase":
                if row[field] not in PHASES:
                    raise ValueError("A simulator trace row names an unknown phase.")
            elif field in WORD_FIELDS or field == "instruction":
                length = 8 if field == "instruction" else 16
                if len(row[field]) != length or any(char not in "0123456789abcdef" for char in row[field]):
                    raise ValueError(f"A simulator trace row has an invalid {field} word.")
            else:
                row[field] = int(row[field])
        if any(row[field] not in (0, 1) for field in BIT_FIELDS):
            raise ValueError("A simulator trace row has an invalid state bit.")
        index = row["index"]
        if not 0 <= index < len(traces):
            raise ValueError("The simulator invents a case index.")
        trace = traces[index]
        if row["cycle"] != len(trace) or len(trace) >= MAX_CYCLES:
            raise ValueError("The simulator omits, repeats, or exceeds a bounded clock step.")
        trace.append(row)
    samples = []
    for index, (case, trace, wanted) in enumerate(zip(corpus["cases"], traces, expectations)):
        observations = {}
        for phase in ("before", "after"):
            matching = [step for step, row in enumerate(trace) if row["phase"] == phase]
            if len(matching) != 1:
                raise ValueError(f"The simulator omits or repeats the {phase} observation for case {index}.")
            observations[phase] = matching[0]
        if trace[0]["phase"] != "reset" or observations["before"] >= observations["after"] or observations["after"] != len(trace) - 1:
            raise ValueError("The simulator changes the declared reset and event order.")
        differences = [
            {"phase": phase, "field": field, "expected": value, "actual": trace[observations[phase]].get(field)}
            for phase in ("before", "after") for field, value in wanted[phase].items()
            if trace[observations[phase]].get(field) != value
        ]
        samples.append({
            "case_id": case["id"], "input": case, "expected": wanted,
            "observations": observations, "trace": trace, "differences": differences,
        })
    return samples


def source_variants(inputs, out):
    document = json.loads((inputs / "variants.json").read_text())
    if document["schema"] != 1:
        raise ValueError("The companion schema is unsupported.")
    original = (inputs / "upstream/fursoy_s1_csr.sv").read_text()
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
        for filename in ("fursoy_s1_pkg.sv", "fursoy_s1_decode.sv", "LICENSE"):
            shutil.copyfile(inputs / "upstream" / filename, directory / filename)
        if name != "original":
            source = f"// Compiler-lab changed this CSR module for the {name} regression control.\n" + source
        (directory / "fursoy_s1_csr.sv").write_text(source, encoding="utf-8")
    return entries


def observe(entry, inputs, out, corpus, expectations, stimulus, timeout):
    name = entry["name"]
    directory = out / "sources" / name
    work = out / "candidates" / name
    work.mkdir(parents=True)
    record = {
        "name": name, "expected_sample_outcome": entry["expected_sample_outcome"],
        "source_closure": [{"path": path.name, "sha256": digest(path)} for path in sorted(directory.iterdir()) if path.is_file()],
        "top": "fursoy_traps_tb", "parameters": {}, "clock_bound": MAX_CYCLES,
        "stimulus_sha256": digest(stimulus), "sample_outcome": "unchecked",
        "formal_equivalence": "not_checked", "outcome": "unverified", "samples": [],
    }
    build = execute([
        shutil.which("verilator"), "--binary", "--timing", "-j", "2", "-Wno-fatal",
        "--top-module", "fursoy_traps_tb", "--Mdir", work / "build",
        "-MAKEFLAGS", "CXX=" + shlex.quote(shutil.which("c++")), f"-I{directory}",
        directory / "fursoy_s1_pkg.sv", directory / "fursoy_s1_decode.sv",
        directory / "fursoy_s1_csr.sv", inputs / "tb.sv",
    ], work, timeout)
    save(work / "build.json", build)
    if build["status"] != "success":
        record["outcome"] = (
            "timeout" if build["status"] == "timeout" else
            "unsupported" if "%Error-UNSUPPORTED" in build["stderr"] else "harness_error"
        )
        record["detail"] = f"The simulator build ended with {record['outcome']}."
    else:
        executable = work / "build/Vfursoy_traps_tb"
        record["executable_sha256"] = digest(executable)
        simulation = execute([executable, "+verilator+quiet", f"+stimulus={stimulus}"], work, timeout)
        save(work / "simulation.json", simulation)
        if simulation["status"] != "success":
            record["outcome"] = "timeout" if simulation["status"] == "timeout" else "harness_error"
            record["detail"] = f"The simulator execution ended with {record['outcome']}."
        else:
            try:
                samples = parse_traces(simulation["stdout"], corpus, expectations)
            except (ValueError, KeyError) as error:
                record.update(outcome="harness_error", detail=str(error))
            else:
                record["samples"] = samples
                record["mismatches"] = [index for index, sample in enumerate(samples) if sample["differences"]]
                record["sample_outcome"] = "fail" if record["mismatches"] else "pass"
                record["outcome"] = "fail" if record["mismatches"] else "unverified"
                record["detail"] = (
                    "The declared trap trace disagrees with the independent contract." if record["mismatches"] else
                    "All declared trap traces agree. Formal equivalence remains unchecked."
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
        "schema": 1, "kind": "compiler-lab-fursoy-traps-regression", "outcome": "unverified",
        "claim": "Finite CSR trap regression controls.", "clock_bound": MAX_CYCLES,
        "formal_equivalence": {"outcome": "unverified", "detail": "No whole-core or formal equivalence check runs in this profile."},
        "stimulus_boundary": "Injected instruction words, CSR issue and retirement, and IRQ pins. No fetched program executes.",
        "decode_observation": "Decoder exception and cause use the pre-edge sample. Architectural CSR fields use the post-edge state.",
        "fetched_execution": {"outcome": "unsupported", "detail": "This adapter has no core fetch or architectural register-file boundary."},
        "candidates": [],
    }
    try:
        inputs, manifest, inventory = retain_inputs(ROOT, out, CHECKER_FILES)
        corpus, expectations, stimulus = prepare_stimulus(inputs, out)
        entries = source_variants(inputs, out)
        report.update(
            contract=corpus["contract"], provenance=manifest, inputs=inventory,
            stimulus_sha256=digest(stimulus), cases=len(corpus["cases"]),
            replay_command=[sys.executable, str(inputs / "qualify.py"), "--out", str(out.with_name(out.name + "-replay"))],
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
                candidate = observe(entry, inputs, out, corpus, expectations, stimulus, args.timeout_seconds)
                report["candidates"].append(candidate)
                print(f"{candidate['name']}: {candidate['outcome']} (samples: {candidate['sample_outcome']})")
            successful = all(candidate["sample_outcome"] == candidate["expected_sample_outcome"] for candidate in report["candidates"])
            blocked = next((candidate for candidate in report["candidates"] if candidate["sample_outcome"] == "unchecked"), None)
            report.update(
                outcome=blocked["outcome"] if blocked else "pass" if successful else "fail",
                detail=blocked["detail"] if blocked else
                "The finite trap controls match their declared outcomes." if successful else
                "A finite trap control differs from its declared outcome.",
            )
    except (OSError, ValueError, KeyError) as error:
        report.update(outcome="harness_error", detail=str(error))
    save(out / "report.json", report)
    print(f"Regression controls: {report['outcome']}")
    print(f"Report: {out / 'report.json'}")
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

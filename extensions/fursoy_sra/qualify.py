#!/usr/bin/env python3
"""Qualify pinned Fursoy SRA and SRAW through the existing RTL command."""

import argparse
import hashlib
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
CONTRACT = "fursoy-signed-shifts-rv64-v1"
OPERATIONS = {"sra": "signed-scale", "sraw": "signed-scale-word"}
VARIANTS = ("original", "logical-shift", "sign-fill", "word-extension", "shift-mask")
CHECKER_FILES = (
    "qualify.py", "reference.py", "corpus.json", "manifest.json", "variants.json",
    "reference-sra.v", "reference-sraw.v", "adapter-sra.sv", "adapter-sraw.sv",
)


def source_variants(inputs, out):
    document = json.loads((inputs / "variants.json").read_text())
    entries = document["variants"]
    if document["schema"] != 1 or [entry["name"] for entry in entries] != list(VARIANTS):
        raise ValueError("The source controls differ from the frozen inventory.")
    original = (inputs / "upstream/fursoy_s1_alu.sv").read_text()
    for entry in entries:
        source = original
        for edit in entry["edits"]:
            if source.count(edit["old"]) != edit["count"]:
                raise ValueError(f"The source edit does not match its target: {entry['name']}")
            source = source.replace(edit["old"], edit["new"], edit["count"])
        directory = out / "sources" / entry["name"]
        directory.mkdir(parents=True)
        for name in ("fursoy_s1_pkg.sv", "LICENSE"):
            shutil.copyfile(inputs / "upstream" / name, directory / name)
        destination = directory / "fursoy_s1_alu.sv"
        if entry["name"] == "original":
            shutil.copyfile(inputs / "upstream/fursoy_s1_alu.sv", destination)
        else:
            destination.write_text(
                f"// Compiler-lab changed this source for the {entry['name']} control.\n" + source,
                encoding="utf-8",
            )
    return entries


def read_corpus(inputs):
    corpus = json.loads((inputs / "corpus.json").read_text())
    cases = corpus["cases"]
    if corpus["schema"] != 1 or corpus["contract"] != CONTRACT or not cases:
        raise ValueError("The corpus does not declare the frozen shift contract.")
    if len({case["id"] for case in cases}) != len(cases):
        raise ValueError("The corpus repeats a case identity.")
    for case in cases:
        if case["operation"] not in OPERATIONS:
            raise ValueError("The corpus names an unsupported operation.")
        for field in ("x", "y"):
            if not 0 <= int(case[field], 16) < 1 << 64:
                raise ValueError("A corpus word exceeds the unsigned 64-bit domain.")
    if {case["operation"] for case in cases} != set(OPERATIONS):
        raise ValueError("The corpus omits a separate shift obligation.")
    return corpus


def tool_inventory(out, binary, timeout):
    tools, missing = identify_tools(out, timeout)
    for name, arguments in (
        ("sv2v", ["--version"]), ("yosys", ["-V"]),
        ("iverilog", ["-V"]), ("vvp", ["-V"]),
    ):
        path = shutil.which(name)
        if path is None:
            missing.append(name)
            continue
        tools[name] = {
            "path": path, "resolved_path": str(Path(path).resolve()),
            "sha256": digest(Path(path).resolve()),
            **execute([path, *arguments], out, timeout),
        }
    tools["compiler-lab"] = {
        "path": str(binary), "sha256": digest(binary),
        **execute([binary, "--version"], out, timeout),
    }
    return tools, missing


def testbench(cases):
    lines = [
        "module fursoy_sra_tb;", "timeunit 1ns; timeprecision 1ps;",
        "logic [63:0] x, y; wire [63:0] out;",
        "signed_scale dut(.x(x), .y(y), .out(out));", "initial begin",
    ]
    for index, case in enumerate(cases):
        x, y = (int(case[field], 16) for field in ("x", "y"))
        lines.append(f'x=64\'h{x:016x}; y=64\'h{y:016x}; #1; $display("ROW {index} %016h", out);')
    lines.extend(["$finish;", "end", "endmodule", ""])
    return "\n".join(lines)


def native_samples(operation, cases, inputs, directory, work, timeout):
    bench = work / "testbench.sv"
    bench.write_text(testbench(cases), encoding="utf-8")
    build = execute([
        shutil.which("verilator"), "--binary", "--timing", "-j", "2", "-Wno-fatal",
        "--top-module", "fursoy_sra_tb", "--Mdir", work / "build",
        "-MAKEFLAGS", "CXX=" + shlex.quote(shutil.which("c++")), f"-I{directory}",
        directory / "fursoy_s1_pkg.sv", directory / "fursoy_s1_alu.sv",
        inputs / f"adapter-{operation}.sv", bench,
    ], work, timeout)
    save(work / "build.json", build)
    if build["status"] != "success":
        outcome = "timeout" if build["status"] == "timeout" else "unsupported" if "%Error-UNSUPPORTED" in build["stderr"] else "harness_error"
        return {"outcome": outcome, "sample_outcome": "unchecked", "detail": "The raw RTL build did not complete."}
    executable = work / "build/Vfursoy_sra_tb"
    simulation = execute([executable, "+verilator+quiet"], work, timeout)
    save(work / "simulation.json", simulation)
    if simulation["status"] != "success":
        return {
            "outcome": "timeout" if simulation["status"] == "timeout" else "harness_error",
            "sample_outcome": "unchecked", "detail": "The raw RTL execution did not complete.",
        }
    values = []
    for line in simulation["stdout"].splitlines():
        if not line.startswith("ROW "):
            continue
        fields = line.split()
        if len(fields) != 3 or int(fields[1]) != len(values):
            raise ValueError("The raw simulator omits or repeats a sample identity.")
        if len(fields[2]) != 16 or any(char not in "0123456789abcdef" for char in fields[2]):
            raise ValueError("The raw simulator does not emit a complete defined word.")
        values.append(int(fields[2], 16))
    if len(values) != len(cases):
        raise ValueError("The raw simulator omits or invents samples.")
    samples = []
    for case, actual in zip(cases, values):
        wanted = expected(operation, int(case["x"], 16), int(case["y"], 16))
        samples.append({
            "case_id": case["id"], "x": case["x"], "y": case["y"],
            "expected": f"{wanted:016x}", "actual": f"{actual:016x}", "agree": wanted == actual,
        })
    mismatches = [index for index, sample in enumerate(samples) if not sample["agree"]]
    return {
        "sample_outcome": "fail" if mismatches else "pass",
        "samples": samples, "mismatches": mismatches, "executable_sha256": digest(executable),
        "testbench_sha256": digest(bench),
    }


def observe(entry, operation, inputs, out, binary, corpus, identities, timeout):
    directory = out / "sources" / entry["name"]
    work = out / "candidates" / entry["name"] / operation
    work.mkdir(parents=True)
    record = {
        "name": entry["name"], "operation": operation, "top": "signed_scale", "parameters": {},
        "expected_outcome": entry["expected"][operation], "outcome": "unverified", "sample_outcome": "unchecked",
        "source_closure": [{"path": path.name, "sha256": digest(path)} for path in sorted(directory.iterdir())],
        "equivalence_outcome": "unverified", "formal_equivalence": {"outcome": "unverified"}, "witness_replay": [],
    }
    subject = {
        "contract": CONTRACT, "operation": operation, "top": "signed_scale", "parameters": {},
        "source_closure": record["source_closure"], "adapter_sha256": digest(inputs / f"adapter-{operation}.sv"),
        "reference_sha256": digest(inputs / f"reference-{operation}.v"), "checker_inputs": identities["inputs"],
        "tools": identities["tools"],
    }
    converted = work / "candidate.v"
    conversion = execute([
        shutil.which("sv2v"), "--top=signed_scale", "--write=" + str(converted),
        directory / "fursoy_s1_pkg.sv", directory / "fursoy_s1_alu.sv", inputs / f"adapter-{operation}.sv",
    ], work, timeout)
    save(work / "conversion.json", conversion)
    if conversion["status"] != "success":
        record.update(
            outcome="timeout" if conversion["status"] == "timeout" else "unsupported" if conversion["status"] == "error" else "harness_error",
            detail="The retained SystemVerilog closure did not convert.",
        )
    else:
        subject["converted_sha256"] = digest(converted)
        record["converted_sha256"] = subject["converted_sha256"]
        proof = execute([
            binary, "validate", "rtl-equivalence", "--contract", OPERATIONS[operation],
            "--reference", inputs / f"reference-{operation}.v", "--candidate", converted,
            "--out", work / "proof", "--timeout-ms", str(timeout * 1000),
            "--min-free-mib", "128", "--max-storage-mib", "64",
        ], work, timeout + 10)
        save(work / "proof-command.json", proof)
        proof_report = work / "proof/report.json"
        if proof["status"] == "timeout":
            record.update(outcome="timeout", detail="The RTL checker reached its command deadline.")
        elif not proof_report.is_file():
            record.update(outcome="harness_error", detail="The RTL checker did not retain its report.")
        else:
            formal = json.loads(proof_report.read_text())
            record["formal_equivalence"] = formal
            equivalence = [item for item in formal["observations"] if item["stage"] == "equivalence"]
            formal_outcome = equivalence[0]["outcome"] if len(equivalence) == 1 else (
                formal["outcome"] if formal["outcome"] not in ("pass", "fail") else "harness_error"
            )
            record["equivalence_outcome"] = formal_outcome
            if formal_outcome not in ("pass", "fail"):
                record.update(outcome=formal_outcome, detail="The all-input obligation remains incomplete.")
            else:
                cases = [case for case in corpus["cases"] if case["operation"] == operation]
                witnesses = formal.get("witnesses", [])
                for index, witness in enumerate(witnesses):
                    x, y = witness["input"]
                    cases.append({"id": f"formal-counterexample-{index}", "x": f"0x{x:016x}", "y": f"0x{y:016x}"})
                native = native_samples(operation, cases, inputs, directory, work, timeout)
                record.update(native)
                if native["sample_outcome"] == "unchecked":
                    record["outcome"] = native["outcome"]
                else:
                    for index, witness in enumerate(witnesses):
                        sample = native["samples"][len(cases) - len(witnesses) + index]
                        reproduced = (
                            witness["reproduced"] and witness["replay_outcome"] == "pass"
                            and int(sample["actual"], 16) == witness["actual"]
                            and int(sample["expected"], 16) == witness["expected"] and not sample["agree"]
                        )
                        record["witness_replay"].append({"input": witness["input"], "reproduced": reproduced, "sample": sample})
                    complete = (
                        formal_outcome == native["sample_outcome"]
                        and (formal_outcome == "pass" or bool(witnesses))
                        and all(item["reproduced"] for item in record["witness_replay"])
                    )
                    record.update(
                        outcome=formal_outcome if complete else "harness_error",
                        detail="Raw RTL simulation and the controlled all-input miter agree." if complete else
                        "Raw RTL simulation and the controlled all-input evidence do not establish the same result.",
                    )
    record["subject"] = subject
    record["binding_sha256"] = hashlib.sha256(json.dumps(subject, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    save(work / "report.json", record)
    return record


def main(argv=None):
    default_binary = ROOT / "compiler-lab"
    if not default_binary.is_file():
        default_binary = ROOT.parents[1] / "target/debug/compiler-lab"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--compiler-lab", type=Path, default=default_binary)
    parser.add_argument("--timeout-seconds", type=int, default=120)
    args = parser.parse_args(argv)
    if args.timeout_seconds <= 0:
        parser.error("The command timeout must exceed zero.")
    out = args.out.resolve()
    if out.exists():
        parser.error("The output path must not exist.")
    out.mkdir(parents=True)
    report = {
        "schema": 1, "kind": "compiler-lab-fursoy-sra-qualification", "contract": CONTRACT,
        "outcome": "unverified", "claim": "Separate two-state SRA and SRAW equivalence, not whole-ALU or decoder correctness.",
        "domain": "All 2^128 input valuations for each separate operation. No preconditions.",
        "trust_boundary": "Trust the retained mathematical references, sv2v conversion, simulators, Yosys SAT engine, and checker binary. No kernel proof runs.",
        "candidates": [],
    }
    try:
        inputs, manifest, inventory = retain_inputs(ROOT, out, CHECKER_FILES)
        report.update(provenance=manifest, inputs=inventory)
        corpus = read_corpus(inputs)
        entries = source_variants(inputs, out)
        source_binary = args.compiler_lab.resolve()
        if not source_binary.is_file():
            report.update(outcome="unavailable", detail="The compiler-lab checker binary is absent.")
        else:
            binary = inputs / "compiler-lab"
            shutil.copy2(source_binary, binary)
            inventory.append({"path": "compiler-lab", "sha256": digest(binary)})
            report["replay_command"] = [sys.executable, str(inputs / "qualify.py"), "--out", str(out.with_name(out.name + "-replay"))]
            tools, missing = tool_inventory(out, binary, args.timeout_seconds)
            report["tools"] = tools
            report["environment"] = {name: os.environ.get(name) for name in ("PATH", "CXX", "CC", "VERILATOR_ROOT")}
            if missing:
                report.update(outcome="unavailable", detail="The tool closure lacks: " + ", ".join(missing) + ".")
            elif any(item["status"] != "success" for item in tools.values()):
                outcome = "timeout" if any(item["status"] == "timeout" for item in tools.values()) else "harness_error"
                report.update(outcome=outcome, detail="A tool identity command did not succeed.")
            else:
                identities = {"inputs": inventory, "tools": {name: item["sha256"] for name, item in tools.items()}}
                for entry in entries:
                    for operation in OPERATIONS:
                        candidate = observe(entry, operation, inputs, out, binary, corpus, identities, args.timeout_seconds)
                        report["candidates"].append(candidate)
                        print(f"{entry['name']} {operation}: {candidate['outcome']} (samples: {candidate['sample_outcome']})")
                blocked = next((item for item in report["candidates"] if item["outcome"] not in ("pass", "fail")), None)
                successful = all(item["outcome"] == item["expected_outcome"] for item in report["candidates"])
                report.update(
                    outcome=blocked["outcome"] if blocked else "pass" if successful else "fail",
                    detail=blocked["detail"] if blocked else "All separate shift controls match their declared outcomes." if successful else
                    "A separate shift control differs from its declared outcome.",
                )
    except (OSError, ValueError, KeyError) as error:
        report.update(outcome="harness_error", detail=str(error))
    save(out / "report.json", report)
    print(f"Qualification controls: {report['outcome']}")
    print(f"Report: {out / 'report.json'}")
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

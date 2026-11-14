#!/usr/bin/env python3
"""Qualify pinned Fursoy FIFO safety at three explicit finite capacities."""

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
from reference import COVER_IDS, expected


ROOT = Path(__file__).resolve().parent
CONTRACT = "fursoy-fifo-bounded-v1"
WIDTH = 8
BOUND = 16
CAPACITIES = (1, 2, 3)
VARIANTS = ("original", "pointer", "count", "order", "stalled-data", "flush")
CHECKER_FILES = (
    "qualify.py", "reference.py", "corpus.json", "tb.sv", "formal.v", "variants.json", "manifest.json",
    "contracts/depth-1.json", "contracts/depth-2.json", "contracts/depth-3.json",
)
INPUTS = ("rst", "flush", "in_valid", "in_data", "out_ready")
OUTPUTS = ("in_ready", "out_valid", "out_data")
TRACE_FIELDS = ("index", "cycle", "phase", "rst", "flush", "in_valid", "in_data", "out_ready", "in_ready", "out_valid", "out_data")


def source_variants(inputs, out):
    document = json.loads((inputs / "variants.json").read_text())
    entries = document["variants"]
    if document["schema"] != 1 or [entry["name"] for entry in entries] != list(VARIANTS):
        raise ValueError("The source controls differ from the frozen inventory.")
    original_path = inputs / "upstream/fursoy_fifo.sv"
    original = original_path.read_text()
    for entry in entries:
        source = original
        for edit in entry["edits"]:
            if source.count(edit["old"]) != edit["count"]:
                raise ValueError(f"The source edit does not match its target: {entry['name']}")
            source = source.replace(edit["old"], edit["new"], edit["count"])
        directory = out / "sources" / entry["name"]
        directory.mkdir(parents=True)
        shutil.copyfile(inputs / "upstream/LICENSE", directory / "LICENSE")
        if entry["name"] == "original":
            shutil.copyfile(original_path, directory / "fursoy_fifo.sv")
        else:
            (directory / "fursoy_fifo.sv").write_text(
                f"// Compiler-lab changed this source for the {entry['name']} control.\n" + source,
                encoding="utf-8",
            )
    return entries


def read_corpus(inputs):
    corpus = json.loads((inputs / "corpus.json").read_text())
    cases = corpus["cases"]
    if (corpus["schema"], corpus["contract"], corpus["width"], corpus["bound"]) != (1, CONTRACT, WIDTH, BOUND) or not cases:
        raise ValueError("The corpus does not declare the frozen FIFO profile.")
    if len({case["id"] for case in cases}) != len(cases) or {case["capacity"] for case in cases} != set(CAPACITIES):
        raise ValueError("The corpus omits or repeats a profile identity.")
    for case in cases:
        cycles = case["cycles"]
        if not 1 <= len(cycles) <= BOUND or cycles[0]["rst"] != 1:
            raise ValueError("A FIFO trace needs an initial reset and an explicit finite bound.")
        for cycle in cycles:
            if any(cycle[name] not in (0, 1) for name in INPUTS if name != "in_data"):
                raise ValueError("A FIFO control bit exceeds the two-state domain.")
            if not 0 <= int(cycle["in_data"], 16) < 1 << WIDTH:
                raise ValueError("A FIFO input word exceeds the frozen width.")
    return corpus


def tool_inventory(out, binary, timeout):
    tools, missing = identify_tools(out, timeout)
    for name, arguments in (("sv2v", ["--version"]), ("yosys", ["-V"])):
        path = shutil.which(name)
        if path is None:
            missing.append(name)
            continue
        tools[name] = {
            "path": path, "resolved_path": str(Path(path).resolve()),
            "sha256": digest(Path(path).resolve()), **execute([path, *arguments], out, timeout),
        }
    tools["compiler-lab"] = {
        "path": str(binary), "sha256": digest(binary), **execute([binary, "--version"], out, timeout),
    }
    return tools, missing


def wave_values(signal, width, bound):
    data = iter(signal.get("data", []))
    value = None
    values = []
    for symbol in signal["wave"]:
        if symbol in "01":
            value = int(symbol)
        elif symbol in "=23456789":
            word = next(data, "")
            value = int(word, 2) if len(word) == width and all(bit in "01" for bit in word) else None
        elif symbol != ".":
            value = None
        values.append(value)
    if len(values) != bound + 1:
        raise ValueError("The solver witness omits or invents a bounded step.")
    return values


def model_case(path, kind, item, capacity):
    wave = json.loads(path.read_text())
    signals = {signal["name"]: signal for signal in wave["signal"]}
    values = {}
    for name in (*INPUTS, *OUTPUTS, item["signal"]):
        if name not in signals:
            raise ValueError(f"The solver witness omits the public signal {name}.")
        width = WIDTH if name in ("in_data", "out_data") else 1
        values[name] = wave_values(signals[name], width, BOUND)[1:]
        if any(value is None or value >= 1 << width for value in values[name]):
            raise ValueError(f"The solver witness lacks a complete two-state value for {name}.")
    initial_memory = []
    memory_origins = []
    for slot in range(capacity):
        name = f"candidate.mem[{slot}]"
        if name in signals:
            initial = wave_values(signals[name], WIDTH, BOUND)[0]
            if initial is None:
                raise ValueError("The solver witness omits a defined initial memory word.")
            memory_origins.append("solver-model")
        else:
            initial = 0
            memory_origins.append("unconstrained-state-completion")
        initial_memory.append(f"0x{initial:02x}")
    cycles = []
    for step in range(BOUND):
        cycles.append({name: f"0x{values[name][step]:02x}" if name == "in_data" else values[name][step] for name in INPUTS})
    if cycles[0]["rst"] != 1:
        raise ValueError("The solver witness does not retain its initial reset.")
    case = {
        "id": f"formal-{kind}-{item['id']}", "capacity": capacity,
        "cycles": cycles, "initial_memory": initial_memory,
        "initial_memory_origin": memory_origins,
    }
    model_outputs = [{name: f"{values[name][step]:02x}" if name == "out_data" else values[name][step] for name in OUTPUTS} for step in range(BOUND)]
    asserted = [step for step, value in enumerate(values[item["signal"]]) if value == 1]
    if not asserted or (kind == "cover" and BOUND - 1 not in asserted):
        raise ValueError("The solver witness does not establish its named observation.")
    return {
        "kind": kind, "id": item["id"], "signal": item["signal"],
        "path": str(path.name), "sha256": digest(path), "case": case,
        "outputs": model_outputs, "asserted_steps": asserted,
    }


def formal_models(proof, work, capacity):
    models = []
    for kind, items, result, field in (
        ("property", proof["safety"], "rejected", "counterexample"),
        ("cover", proof["covers"], "reached", "witness"),
    ):
        for item in items:
            if item["outcome"] != result:
                continue
            metadata = item.get(field)
            if metadata is None:
                raise ValueError("A solver observation omits its concrete model.")
            name = metadata["path"]
            if Path(name).name != name:
                raise ValueError("A solver model path is not a local file name.")
            models.append(model_case(work / "proof/counterexamples" / name, kind, item, capacity))
    return models


def stimulus_files(cases, work, capacity):
    rows = []
    memories = []
    for index, case in enumerate(cases):
        memory = case["initial_memory"]
        if len(memory) != capacity:
            raise ValueError("An initial memory record differs from the FIFO capacity.")
        memories.append(" ".join([str(index), *(f"{int(word, 16):02x}" for word in memory)]))
        for step, cycle in enumerate(case["cycles"]):
            rows.append(" ".join([
                str(index), str(step), str(cycle["rst"]), str(cycle["flush"]), str(cycle["in_valid"]),
                f"{int(cycle['in_data'], 16):02x}", str(cycle["out_ready"]),
            ]))
    stimulus = work / "stimulus.txt"
    memory_file = work / "initial-memory.txt"
    stimulus.write_text("\n".join(rows) + "\n", encoding="utf-8")
    memory_file.write_text("\n".join(memories) + "\n", encoding="utf-8")
    return stimulus, memory_file


def parse_samples(stdout, cases):
    rows = []
    for line in stdout.splitlines():
        if not line.startswith("TRACE "):
            continue
        words = line.split()[1:]
        if len(words) != len(TRACE_FIELDS):
            raise ValueError("A raw FIFO trace row has the wrong field count.")
        row = dict(zip(TRACE_FIELDS, words))
        for name in TRACE_FIELDS:
            if name == "phase":
                if row[name] not in ("before", "after"):
                    raise ValueError("A raw FIFO trace names an unknown phase.")
            elif name in ("in_data", "out_data"):
                if len(row[name]) != 2 or any(char not in "0123456789abcdef" for char in row[name]):
                    raise ValueError("A raw FIFO trace omits a complete defined byte.")
            else:
                row[name] = int(row[name])
        rows.append(row)
    if len(rows) != 2 * sum(len(case["cycles"]) for case in cases):
        raise ValueError("The raw simulator omits or invents a clock observation.")
    samples = []
    cursor = 0
    for index, case in enumerate(cases):
        wanted = expected(case)
        actual = rows[cursor:cursor + len(wanted["trace"])]
        cursor += len(actual)
        differences = []
        for row, target in zip(actual, wanted["trace"], strict=True):
            step = target["cycle"]
            if row["index"] != index or (row["cycle"], row["phase"]) != (step, target["phase"]):
                raise ValueError("The raw simulator changes a case, cycle, or clock phase.")
            for name in INPUTS:
                value = f"{int(case['cycles'][step][name], 16):02x}" if name == "in_data" else case["cycles"][step][name]
                if row[name] != value:
                    raise ValueError("The raw simulator changes a retained input value.")
            for name in OUTPUTS:
                if row[name] != target[name]:
                    differences.append({"cycle": step, "phase": row["phase"], "field": name, "expected": target[name], "actual": row[name]})
        samples.append({"case_id": case["id"], "input": case, "expected": wanted, "trace": actual, "differences": differences})
    return samples


def observed_covers(sample):
    capacity = sample["input"]["capacity"]
    occupancy = pushes = pops = 0
    previous_stall = False
    reached = {"assumptions-satisfiable"}
    for row in sample["trace"][::2]:
        if row["rst"] or row["flush"]:
            if occupancy > 0:
                reached.add("reset-nonempty" if row["rst"] else "flush-nonempty")
            occupancy = pushes = pops = 0
            previous_stall = False
            continue
        push = bool(row["in_valid"] and row["in_ready"])
        pop = bool(row["out_valid"] and row["out_ready"])
        stall = bool(row["out_valid"] and not row["out_ready"])
        if occupancy == capacity:
            reached.add("full-state")
        if occupancy == 0 and pops:
            reached.add("empty-after-drain")
        if push and pop:
            reached.add("simultaneous-push-pop")
            if occupancy == capacity:
                reached.add("full-replacement-reachable")
        if pushes > 2 * capacity and pops >= capacity:
            reached.add("wraparound")
        if previous_stall and stall:
            reached.add("repeated-stalls")
        occupancy += int(push) - int(pop)
        pushes += int(push)
        pops += int(pop)
        previous_stall = stall
    return [identity for identity in COVER_IDS if identity in reached]


def native_samples(capacity, cases, inputs, directory, work, timeout):
    stimulus, memory_file = stimulus_files(cases, work, capacity)
    build = execute([
        shutil.which("verilator"), "--binary", "--timing", "-j", "2", "-Wno-fatal",
        "--top-module", "fursoy_fifo_tb", "--Mdir", work / "build",
        "-GWIDTH=8", f"-GDEPTH={capacity}", "-MAKEFLAGS", "CXX=" + shlex.quote(shutil.which("c++")),
        directory / "fursoy_fifo.sv", inputs / "tb.sv",
    ], work, timeout)
    save(work / "build.json", build)
    if build["status"] != "success":
        outcome = "timeout" if build["status"] == "timeout" else "unsupported" if "%Error-UNSUPPORTED" in build["stderr"] else "harness_error"
        return {"outcome": outcome, "sample_outcome": "unchecked", "detail": "The raw FIFO build did not complete."}
    executable = work / "build/Vfursoy_fifo_tb"
    simulation = execute([executable, "+verilator+quiet", "+stimulus=" + str(stimulus), "+initial=" + str(memory_file)], work, timeout)
    save(work / "simulation.json", simulation)
    if simulation["status"] != "success":
        return {
            "outcome": "timeout" if simulation["status"] == "timeout" else "harness_error",
            "sample_outcome": "unchecked", "detail": "The raw FIFO execution did not complete.",
        }
    samples = parse_samples(simulation["stdout"], cases)
    for sample in samples:
        sample["observed_covers"] = observed_covers(sample)
    return {
        "sample_outcome": "fail" if any(sample["differences"] for sample in samples) else "pass",
        "samples": samples, "mismatches": [index for index, sample in enumerate(samples) if sample["differences"]],
        "executable_sha256": digest(executable), "stimulus_sha256": digest(stimulus), "initial_memory_sha256": digest(memory_file),
    }


def bounded_outcome(proof):
    outcomes = [item["outcome"] for item in proof["safety"]]
    if not outcomes or any(outcome not in ("proved", "rejected") for outcome in outcomes):
        return "unsupported"
    if "rejected" in outcomes:
        return "fail"
    complete = (
        len(outcomes) == 8 and proof["completeness"]["checked_bound"] == BOUND
        and not proof["completeness"]["shallow"]
        and {item["id"] for item in proof["covers"]} == set(COVER_IDS)
        and all(item["outcome"] == "reached" for item in proof["covers"])
    )
    return "pass" if complete else "unverified"


def observe(entry, capacity, inputs, out, binary, corpus, identities, timeout):
    directory = out / "sources" / entry["name"]
    work = out / "candidates" / entry["name"] / f"depth-{capacity}"
    work.mkdir(parents=True)
    record = {
        "name": entry["name"], "capacity": capacity, "parameters": {"WIDTH": WIDTH, "DEPTH": capacity},
        "expected_outcome": entry["expected"][str(capacity)], "target_property": entry["target_property"],
        "outcome": "unverified", "sample_outcome": "unchecked", "bounded_outcome": "unverified",
        "bounded_safety": {"outcome": "unverified"}, "witness_replay": [],
    }
    subject = {
        "contract": CONTRACT, "parameters": record["parameters"], "checked_bound": BOUND,
        "top": "fursoy_fifo_formal", "native_top": "fursoy_fifo_tb",
        "source_closure": [{"path": path.name, "sha256": digest(path)} for path in sorted(directory.iterdir())],
        "checker_inputs": identities["inputs"], "tools": identities["tools"],
        "initial_state": "Arbitrary candidate state in the formal model. Concrete replay retains every initial memory word.",
    }
    converted = work / "candidate.v"
    conversion = execute([shutil.which("sv2v"), "--top=fursoy_fifo", "--write=" + str(converted), directory / "fursoy_fifo.sv"], work, timeout)
    save(work / "conversion.json", conversion)
    if conversion["status"] != "success":
        record.update(
            outcome="timeout" if conversion["status"] == "timeout" else "unsupported" if conversion["status"] == "error" else "harness_error",
            detail="The retained FIFO source did not convert.",
        )
    else:
        subject["converted_sha256"] = digest(converted)
        proof_command = execute([
            binary, "validate", "rtl-protocol", "--contract", inputs / f"contracts/depth-{capacity}.json",
            "--rtl", converted, "--harness", inputs / "formal.v", "--depth", str(BOUND),
            "--out", work / "proof", "--timeout-ms", str(timeout * 1000),
            "--min-free-mib", "128", "--max-storage-mib", "64",
        ], work, timeout * 20)
        save(work / "proof-command.json", proof_command)
        proof_path = work / "proof/report.json"
        if proof_command["status"] == "timeout":
            record.update(outcome="timeout", detail="The bounded FIFO checker reached its command deadline.")
        elif not proof_path.is_file():
            record.update(outcome="harness_error", detail="The bounded FIFO checker did not retain its report.")
        else:
            proof = json.loads(proof_path.read_text())
            record["bounded_safety"] = proof
            formal = bounded_outcome(proof)
            record["bounded_outcome"] = formal
            if formal not in ("pass", "fail"):
                record.update(outcome=formal, detail="The bounded safety properties or reachability covers remain incomplete.")
            else:
                models = formal_models(proof, work, capacity)
                cases = [
                    {**case, "initial_memory": ["0x00"] * capacity}
                    for case in corpus["cases"] if case["capacity"] == capacity
                ]
                cases.extend(model["case"] for model in models)
                native = native_samples(capacity, cases, inputs, directory, work, timeout)
                record.update(native)
                if native["sample_outcome"] == "unchecked":
                    record["outcome"] = native["outcome"]
                else:
                    for model, sample in zip(models, native["samples"][-len(models):], strict=True):
                        observed = sample["trace"][::2]
                        ports_match = all(all(row[name] == values[name] for name in OUTPUTS) for row, values in zip(observed, model["outputs"], strict=True))
                        established = bool(sample["differences"]) if model["kind"] == "property" else model["id"] in sample["observed_covers"]
                        record["witness_replay"].append({
                            "kind": model["kind"], "id": model["id"], "signal": model["signal"],
                            "model_path": model["path"], "model_sha256": model["sha256"],
                            "case_id": sample["case_id"], "initial_memory": model["case"]["initial_memory"],
                            "initial_memory_origin": model["case"]["initial_memory_origin"],
                            "asserted_steps": model["asserted_steps"], "ports_match": ports_match,
                            "reproduced": ports_match and established,
                        })
                    rejected = {item["id"] for item in proof["safety"] if item["outcome"] == "rejected"}
                    target = entry["target_property"]
                    intended = record["expected_outcome"] != "fail" or target in rejected
                    record["target_rejected"] = target in rejected if target else None
                    native_covers = {identity for sample in native["samples"] for identity in sample["observed_covers"]}
                    record["native_covers"] = [identity for identity in COVER_IDS if identity in native_covers]
                    complete = (
                        formal == native["sample_outcome"] and intended
                        and all(item["reproduced"] for item in record["witness_replay"])
                        and (bool(rejected) if formal == "fail" else native_covers == set(COVER_IDS))
                    )
                    record.update(
                        outcome=formal if complete else "harness_error",
                        detail="Raw FIFO traces and retained bounded solver models agree." if complete else
                        "Raw FIFO traces and bounded solver models do not establish the same result.",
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
        "schema": 1, "kind": "compiler-lab-fursoy-fifo-qualification", "contract": CONTRACT,
        "width": WIDTH, "capacities": list(CAPACITIES), "checked_bound": BOUND,
        "outcome": "unverified", "candidates": [],
        "claim": "FIFO safety and reachability through 16 explicit formal steps for three fixed capacities.",
        "induction": {"outcome": "unverified", "detail": "No inductive invariant proof runs."},
        "eventual_delivery": {"outcome": "unverified", "detail": "No fairness assumption or eventual-delivery proof runs."},
        "trust_boundary": "Trust the queue contracts, sv2v conversion, Verilator, Yosys lowering and SAT engine, and the retained checker binary. No kernel proof runs.",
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
                    for capacity in CAPACITIES:
                        candidate = observe(entry, capacity, inputs, out, binary, corpus, identities, args.timeout_seconds)
                        report["candidates"].append(candidate)
                        print(f"{entry['name']} depth {capacity}: {candidate['outcome']} (samples: {candidate['sample_outcome']})")
                blocked = next((item for item in report["candidates"] if item["outcome"] not in ("pass", "fail")), None)
                successful = all(item["outcome"] == item["expected_outcome"] for item in report["candidates"])
                report.update(
                    outcome=blocked["outcome"] if blocked else "pass" if successful else "fail",
                    detail=blocked["detail"] if blocked else "All finite FIFO controls match their declared outcomes." if successful else
                    "A finite FIFO control differs from its declared outcome.",
                )
    except (OSError, ValueError, KeyError) as error:
        report.update(outcome="harness_error", detail=str(error))
    save(out / "report.json", report)
    print(f"Qualification controls: {report['outcome']}")
    print(f"Report: {out / 'report.json'}")
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

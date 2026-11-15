#!/usr/bin/env python3
"""Check bounded u32 matrix schedules, execute native code, and retain replay evidence."""

import argparse
import copy
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import sys
import time

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parent))
from fursoy_runtime import digest, execute
from integer_matmul import model, native, plans, reference

PROFILE = "compiler-lab-u32-matmul-v1"
FILES = ("qualify.py", "model.py", "native.py", "plans.py", "reference.py", "corpus.json")
VARIANTS = ("naive", "interchanged", "blocked")
MAX_JSON = 1024 * 1024
MAX_RETAINED_FILES = 4096
FLAGS = ("-O2", "-std=c11")
LIMIT_WRAPPER = """import json,os,resource,sys
try:
    resource.setrlimit(resource.RLIMIT_FSIZE,(int(sys.argv[1]),int(sys.argv[1])))
    os.execv(sys.argv[3],sys.argv[3:])
except (OSError,ValueError) as error:
    with open(sys.argv[2],"w") as output:
        json.dump({"launcher_error":str(error)},output)
    sys.exit(125)
"""


class Problem(ValueError):
    def __init__(self, outcome, detail):
        super().__init__(detail)
        self.outcome = outcome


def require(condition, detail, outcome="invalid"):
    if not condition:
        raise Problem(outcome, detail)


def load(path, maximum=MAX_JSON):
    require(path.is_file() and path.stat().st_size <= maximum, f"JSON input exceeds its bound or is absent: {path}", "exhausted")
    return json.loads(path.read_text(encoding="utf-8"), parse_constant=lambda value: (_ for _ in ()).throw(ValueError(value)))


def encoded(value):
    return (json.dumps(value, indent=2, allow_nan=False) + "\n").encode()


def words(values):
    return struct.pack("<" + "I" * len(values), *values)

def checked_model(contract, plan, limits):
    return model.check(contract, plan, {name: limits[name] for name in ("max_nodes", "max_steps")})



class Storage:
    def __init__(self, root, limit):
        self.root, self.limit = root, limit

    def used(self):
        return sum(path.stat().st_size for path in self.root.rglob("*") if path.is_file())

    def remaining(self):
        return self.limit - self.used() - min(4 * MAX_JSON, self.limit // 4)

    def put(self, relative, data):
        path = self.root / relative
        previous = path.stat().st_size if path.exists() else 0
        require(path.exists() or sum(1 for item in self.root.rglob("*") if item.is_file()) < MAX_RETAINED_FILES - 2,
                "The retained file inventory budget is exhausted.", "exhausted")
        require(len(data) - previous <= self.remaining(), "The retained output budget is exhausted.", "exhausted")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def save(self, relative, value):
        return self.put(relative, encoded(value))

    def copy(self, source, relative):
        path = self.put(relative, source.read_bytes())
        shutil.copymode(source, path)
        return path


def host():
    return {"system": platform.system(), "machine": platform.machine(), "release": platform.release(), "threads": 1}


def default_request(limits, samples, batch):
    corpus = load(ROOT / "corpus.json")
    request = {"schema": 1, "profile": PROFILE, "limits": limits, "samples": samples, "batch": batch,
               "decision_policy": corpus["decision_policy"], "workloads": []}
    edge = (0, 1, 0xffffffff, 0x80000000, 0x7fffffff, 2, 0xfffffffe, 0x55555555, 0xaaaaaaaa)
    for item in corpus["cases"]:
        m, n, k = (item[key] for key in ("m", "n", "k"))
        contract = {"schema": 1, "profile": PROFILE, "m": m, "n": n, "k": k,
                    "lda": k + 1, "ldb": n + 2, "ldc": n + 1, "input_alias": False}
        a = [edge[(index + item["seed"]) % len(edge)] for index in range(m * contract["lda"])]
        b = [edge[(index * 3 + item["seed"] + 2) % len(edge)] for index in range(k * contract["ldb"])]
        request["workloads"].append({"id": item["id"], "held_out": item["held_out"], "contract": contract,
                                     "a": a, "b": b, "plans": [plans.make_plan(contract, variant, corpus["tile"]) for variant in VARIANTS]})
    return request


def validate_request(request):
    require(set(request) == {"schema", "profile", "limits", "samples", "batch", "decision_policy", "workloads"}, "The request fields differ from the matrix profile.")
    require(type(request["schema"]) is int and request["schema"] == 1 and request["profile"] == PROFILE, "The matrix request profile is unsupported.", "unsupported")
    for name in ("samples", "batch"):
        require(type(request[name]) is int and 1 <= request[name] <= 10000, f"The {name} count exceeds the finite bound.")
    expected_limits = {"max_nodes", "max_steps", "timeout_seconds", "retained_bytes", "native_data_bytes", "input_bytes"}
    limits = request["limits"]
    require(isinstance(limits, dict) and set(limits) == expected_limits, "The request needs all explicit budgets.")
    caps = {"max_nodes": 4096, "max_steps": 200000, "timeout_seconds": 300, "retained_bytes": 64 * MAX_JSON,
            "native_data_bytes": 16 * MAX_JSON, "input_bytes": MAX_JSON}
    for key, cap in caps.items():
        require(type(limits[key]) is int and 1 <= limits[key] <= cap, f"The {key} budget exceeds its profile bound.")
    require(limits["retained_bytes"] >= MAX_JSON, "The retained byte budget must be at least one MiB.")
    require(len(encoded(request)) <= limits["input_bytes"], "The request exceeds its input budget.", "exhausted")
    policy = load(ROOT / "corpus.json")["decision_policy"]
    require(request["decision_policy"] == policy, "The decision policy differs from the frozen policy.")
    workloads = request["workloads"]
    require(isinstance(workloads, list) and 1 <= len(workloads) <= 32, "The request needs one through 32 workloads.")
    seen = set()
    for workload in workloads:
        require(set(workload) == {"id", "held_out", "contract", "a", "b", "plans"}, "A workload has unsupported fields.")
        identity = workload["id"]
        require(isinstance(identity, str) and identity.isascii() and 1 <= len(identity) <= 48 and all(c.isalnum() or c == "-" for c in identity), "A workload needs a safe identifier.")
        require(identity not in seen and type(workload["held_out"]) is bool, "A workload repeats an identity or lacks its split.")
        seen.add(identity)
        model.validate_contract(workload["contract"])
        reference.expected(workload["contract"], workload["a"], workload["b"])
        require(isinstance(workload["plans"], list) and all(type(plan) is dict for plan in workload["plans"])
                and [plan.get("name") for plan in workload["plans"]] == list(VARIANTS),
                "The workload needs three plan objects with compatible variant names.")


def identify_compiler(name, storage, timeout):
    executable = shutil.which(name)
    require(executable is not None, f"The selected compiler is absent: {name}", "unavailable")
    result = execute([executable, "--version"], storage.root, timeout)
    require(result["status"] == "success", "The selected compiler identity command did not complete.", "unavailable")
    target = execute([executable, "-dumpmachine"], storage.root, timeout)
    require(target["status"] == "success", "The compiler target identity did not complete.", "unavailable")
    return {"path": executable, "resolved_path": str(Path(executable).resolve()), "sha256": digest(Path(executable).resolve()),
            "version": result, "target": target, "flags": list(FLAGS)}


def retain_checker(storage):
    for name in FILES:
        storage.copy(ROOT / name, "inputs/integer_matmul/" + name)
    storage.copy(ROOT.parent / "fursoy_runtime.py", "inputs/fursoy_runtime.py")


def bounded_command(arguments, storage, limits):
    require(storage.remaining() > 0, "The retained output budget is exhausted.", "exhausted")
    require(sum(1 for item in storage.root.rglob("*") if item.is_file()) <= MAX_RETAINED_FILES - 6,
            "The command and final receipts exceed the retained file budget.", "exhausted")
    launch_error = storage.root / "commands" / (str(time.monotonic_ns()) + "-launch-error.json")
    launch_error.parent.mkdir(parents=True, exist_ok=True)
    command = [sys.executable, "-c", LIMIT_WRAPPER, str(storage.remaining()), str(launch_error), *map(str, arguments)]
    started = time.perf_counter_ns()
    result = execute(command, storage.root, limits["timeout_seconds"])
    result["elapsed_ns"] = time.perf_counter_ns() - started
    result["subject_arguments"] = list(map(str, arguments))
    if launch_error.exists():
        result["status"] = "harness_error"
        result["launcher"] = load(launch_error)
    if result["exit_code"] == -25:
        result["status"] = "exhausted"
    require(len(result["stdout"].encode()) + len(result["stderr"].encode()) <= MAX_JSON, "The command output budget is exhausted.", "exhausted")
    require(storage.remaining() >= 0, "The command exceeded the retained output budget.", "exhausted")
    return result


def bind(storage, paths):
    return [{"path": str(Path(path).relative_to(storage.root)), "sha256": digest(Path(path))} for path in paths]


def verify_entry(storage, entry):
    for item in entry["bindings"]:
        path = storage.root / item["path"]
        require(path.is_file() and not path.is_symlink() and digest(path) == item["sha256"], f"The checked artifact changed: {item['path']}")


def native_observation(storage, entry, workload, mode, label, samples, batch, limits, instrumented=False):
    verify_entry(storage, entry)
    binary = storage.root / entry["instrumented_executable" if instrumented else "executable"]
    output = storage.root / (label + ".bin")
    output.parent.mkdir(parents=True, exist_ok=True)
    c = workload["contract"]
    payload_bytes = sum(((count + 63) // 64) * 64 for count in (
        c["m"] * c["lda"] * 4, c["k"] * c["ldb"] * 4, c["m"] * c["ldc"] * 4,
        entry["model"]["workspace_bytes"], samples * 8))
    require(payload_bytes <= limits["native_data_bytes"], "The native allocation exceeds its requested payload budget.", "resource_refused")
    result = bounded_command([binary, mode, storage.root / entry["input"], output, samples, batch], storage, limits)
    storage.save(label + ".command.json", result)
    require(result["status"] != "timeout", "The native matrix command reached its deadline.", "timeout")
    require(result["status"] != "harness_error", "The native process launcher did not complete.", "harness_error")
    require(result["status"] != "exhausted", "The native file budget is exhausted.", "exhausted")
    require(result["status"] == "success", "The native matrix command did not complete.", "execution_failure")
    started = time.perf_counter_ns()
    verify_entry(storage, entry)
    record = json.loads(result["stdout"])
    fields = {"schema", "mode", "allocation_ns", "input_ns", "packing_ns", "first_ns", "samples_ns", "batch", "invocations", "sink", "data_bytes", "instrumented"}
    require(set(record) == fields and record["schema"] == 1, "The native timing record is incomplete.")
    require(record["mode"] == mode and record["instrumented"] is instrumented and record["batch"] == batch, "The native execution profile differs from its request.")
    require(record["invocations"] == 1 + samples * batch and len(record["samples_ns"]) == samples, "The native execution count differs from its request.")
    for value in [record[key] for key in ("allocation_ns", "input_ns", "packing_ns", "first_ns", "data_bytes", "sink")] + record["samples_ns"]:
        require(type(value) is int and value >= 0, "A native result has an invalid numeric field.")
    require(record["data_bytes"] == payload_bytes, "The native allocation differs from the checked payload size.")
    expected = reference.expected(workload["contract"], workload["a"], workload["b"])
    require(output.is_file() and output.stat().st_size == len(expected) * 4, "The native output length differs from the frozen contract.", "numerical_mismatch")
    actual = list(struct.unpack("<" + "I" * len(expected), output.read_bytes()))
    require(actual == expected, "The native matrix output differs from the independent oracle.", "numerical_mismatch")
    c = workload["contract"]
    sink = 0
    for iteration in range(samples * batch):
        sink ^= expected[(iteration % c["m"]) * c["ldc"] + iteration % c["n"]]
    require(record["sink"] == sink, "The native result sink differs from the requested work.", "numerical_mismatch")
    record.update(elapsed_ns=result["elapsed_ns"], validation_ns=time.perf_counter_ns() - started,
                  output_sha256=digest(output), output=str(output.relative_to(storage.root)), numeric_words_checked=len(expected))
    storage.save(label + ".json", record)
    return record


def build_entry(storage, workload, plan, compiler, limits, request_path):
    prefix = f"workloads/{workload['id']}/{plan['name']}"
    started = time.perf_counter_ns()
    checked = checked_model(workload["contract"], plan, limits)
    checking_ns = time.perf_counter_ns() - started
    contract_path = storage.save(prefix + "/contract.json", workload["contract"])
    plan_path = storage.save(prefix + "/plan.json", plan)
    model_path = storage.save(prefix + "/model.json", checked)
    input_path = storage.put(prefix + "/input.bin", words(workload["a"] + workload["b"]))
    expected_path = storage.put(prefix + "/expected.bin", words(reference.expected(workload["contract"], workload["a"], workload["b"])))
    paths = [request_path, contract_path, plan_path, model_path, input_path, expected_path]
    entry = {"id": workload["id"], "variant": plan["name"], "held_out": workload["held_out"], "model": checked,
             "checking_ns": checking_ns, "generation_ns": 0, "build_ns": 0, "builds": [], "input": str(input_path.relative_to(storage.root)),
             "panel_identity": {"b_sha256": hashlib.sha256(words(workload["b"])).hexdigest(), "layout": workload["contract"],
                                "lifetime": "One native process with immutable input and one workspace."}}
    for instrumented in (False, True):
        label = "instrumented" if instrumented else "plain"
        started = time.perf_counter_ns()
        source = native.emit(workload["contract"], plan, checked, instrumented=instrumented)
        generation_ns = time.perf_counter_ns() - started
        source_path = storage.put(prefix + "/" + label + ".c", source.encode())
        binary = storage.root / prefix / label
        result = bounded_command([compiler["path"], *FLAGS, source_path, "-o", binary], storage, limits)
        storage.save(prefix + "/" + label + ".build.json", result)
        entry["builds"].append({"instrumented": instrumented, "observation": result})
        require(result["status"] != "timeout", "The matrix build reached its command deadline.", "timeout")
        require(result["status"] != "harness_error", "The compiler process launcher did not complete.", "harness_error")
        require(result["status"] != "exhausted", "The compiler output file budget is exhausted.", "exhausted")
        require(result["status"] == "success" and binary.is_file(), "The generated matrix source did not compile.", "compile_failure")
        entry["instrumented_executable" if instrumented else "executable"] = str(binary.relative_to(storage.root))
        if not instrumented:
            entry["build_ns"], entry["generation_ns"] = result["elapsed_ns"], generation_ns
        paths.extend([source_path, binary])
    entry["bindings"] = bind(storage, paths)
    storage.save(prefix + "/entry.json", entry)
    return entry


def schedule_controls(storage, limits):
    contract = {"schema": 1, "profile": PROFILE, "m": 5, "n": 7, "k": 7, "lda": 8, "ldb": 9, "ldc": 8, "input_alias": False}
    result = []
    control_plans = plans.controls(contract)
    for name, plan in control_plans.items():
        expected = "resource_refused" if name in ("oversized-panels", "understated-traffic") else "invalid"
        try:
            checked = checked_model(contract, plan, limits)
        except model.ModelError as error:
            result.append({"name": name, "outcome": error.outcome, "expected": expected,
                           "detail": str(error), "detected": error.outcome == expected})
        else:
            result.append({"name": name, "outcome": checked["outcome"], "expected": expected,
                           "detail": "The checker accepted a deliberate faulty plan.", "detected": False})
    require(len(result) == 10, "The schedule control inventory is incomplete.")
    storage.save("controls/schedule.json", {"contract": contract, "results": result, "plans": control_plans})
    incomplete = next((item for item in result if not item["detected"]), None)
    if incomplete:
        outcome = incomplete["outcome"] if incomplete["outcome"] in ("exhausted", "unsupported") else "fail"
        raise Problem(outcome, f"The {incomplete['name']} control lacks its expected rejection: {incomplete['detail']}")
    return result


def substitution_controls(storage, entry, workload, limits):
    result = []
    for name, target in (("plan-substitution", "plan.json"), ("executable-substitution", Path(entry["executable"]).name)):
        changed = copy.deepcopy(entry)
        selected = next(item for item in changed["bindings"] if item["path"].endswith("/" + target))
        source = storage.root / selected["path"]
        relative = "controls/" + name + "/" + target
        copied = storage.copy(source, relative)
        selected["path"] = relative
        if name == "plan-substitution":
            value = load(copied)
            value["name"] = "substituted"
            storage.save(relative, value)
        else:
            storage.put(relative, copied.read_bytes() + b"changed")
            changed["executable"] = relative
        try:
            native_observation(storage, changed, workload, "cold", "controls/" + name + "/run", 1, 1, limits)
        except Problem as error:
            require(error.outcome == "invalid" and "artifact changed" in str(error), "A substitution did not fail its binding check.")
            result.append({"name": name, "outcome": error.outcome, "stage": "binding", "process_launched": False, "detail": str(error), "detected": True})
        else:
            raise Problem("fail", "A substituted artifact reached native execution.")
    storage.save("controls/substitution.json", result)
    return result


def verify_bundle(previous, limit):
    manifest = load(previous / "bundle.json")
    require(manifest["schema"] == 1 and manifest["profile"] == PROFILE, "The retained bundle profile is unsupported.", "unsupported")
    files, seen, total = manifest["files"], set(), 0
    require(isinstance(files, list) and len(files) <= MAX_RETAINED_FILES, "The retained inventory exceeds its bound.", "exhausted")
    for item in files:
        relative = Path(item["path"])
        require(not relative.is_absolute() and ".." not in relative.parts and item["path"] not in seen, "The retained inventory has an unsafe or repeated path.")
        seen.add(item["path"])
        path = previous / relative
        require(path.is_file() and not any(parent.is_symlink() for parent in [path, *path.parents] if parent != previous.parent), "A retained artifact is absent or uses a symbolic link.")
        total += path.stat().st_size
        require(total <= limit, "The retained bundle exceeds its byte budget.", "exhausted")
        require(digest(path) == item["sha256"], f"A retained artifact digest differs: {relative}")
    return manifest


def replay_entries(storage, previous, request, limits):
    manifest = verify_bundle(previous, storage.limit)
    old = load(previous / "report.json", 2 * MAX_JSON)
    require(old["outcome"] == "pass", "Only a complete bounded qualification can replay.")
    require(old["host"] == host(), "The native host profile differs from the retained build.", "unsupported")
    for name in FILES:
        require(digest(ROOT / name) == digest(previous / "inputs/integer_matmul" / name), "Use the retained checker revision for this replay.")
    active = {item["path"] for entry in old["entries"] for item in entry["bindings"]}
    active.update({entry["executable"] for entry in old["entries"]})
    active.update({entry["instrumented_executable"] for entry in old["entries"]})
    active.update({item["path"] for item in manifest["files"] if item["path"].startswith("inputs/")})
    for relative in sorted(active):
        storage.copy(previous / relative, relative)
    entries = old["entries"]
    by_id = {item["id"]: item for item in request["workloads"]}
    for entry in entries:
        verify_entry(storage, entry)
        plan_path = next(storage.root / item["path"] for item in entry["bindings"] if item["path"].endswith("/plan.json"))
        started = time.perf_counter_ns()
        checked = checked_model(by_id[entry["id"]]["contract"], load(plan_path), limits)
        require(checked == entry["model"], "The retained model differs from independent replay.")
        entry["original_preparation"] = {name: entry[name] for name in ("checking_ns", "generation_ns", "build_ns")}
        entry.update(build_mode="retained", checking_ns=time.perf_counter_ns() - started, generation_ns=0, build_ns=0)
    return entries, old["compiler"]


def timing_summary(entries, rounds, request, parsing_ns):
    records, pairs = [], []
    for entry in entries:
        own = [row for row in rounds if row["id"] == entry["id"] and row["variant"] == entry["variant"]]
        preparation = entry["checking_ns"] + entry["generation_ns"] + entry["build_ns"] + parsing_ns / len(entries)
        for mode in ("cold", "reused"):
            rows = [row for row in own if row["mode"] == mode]
            kernel = [row["observation"]["samples_ns"][0] / request["batch"] for row in rows]
            complete = [(row["observation"]["elapsed_ns"] + row["observation"]["validation_ns"] + preparation / len(own)) / row["observation"]["invocations"] for row in rows]
            records.append({"id": entry["id"], "variant": entry["variant"], "mode": mode, "held_out": entry["held_out"],
                            "kernel_ns": kernel, "complete_invocation_ns": complete, "median_kernel_ns": statistics.median(kernel),
                            "median_complete_invocation_ns": statistics.median(complete)})
    for workload in request["workloads"]:
        for mode in ("cold", "reused"):
            for index in range(request["samples"]):
                rows = [row for row in rounds if row["id"] == workload["id"] and row["mode"] == mode and row["round"] == index]
                pairs.append({"id": workload["id"], "mode": mode, "round": index,
                              "order": [row["variant"] for row in rows], "samples": {row["variant"]: row["observation"]["samples_ns"][0] for row in rows}})
    ratios = {}
    for mode in ("cold", "reused"):
        values = []
        for workload in request["workloads"]:
            if not workload["held_out"]:
                continue
            selected = {row["variant"]: row for row in records if row["id"] == workload["id"] and row["mode"] == mode}
            baseline = min(selected[name]["median_complete_invocation_ns"] for name in ("naive", "interchanged"))
            blocked = selected["blocked"]["median_complete_invocation_ns"]
            if baseline <= 0 or blocked <= 0:
                return {"rows": records, "paired_samples": pairs, "decision": "INCONCLUSIVE", "detail": "A complete timing value is not positive."}
            values.append(blocked / baseline)
        if not values:
            return {"rows": records, "paired_samples": pairs, "decision": "INCONCLUSIVE", "detail": "The request contains no held-out workload."}
        ratios[mode] = math.exp(sum(math.log(value) for value in values) / len(values))
    return {"rows": records, "paired_samples": pairs, "held_out_geometric_mean_ratios": ratios,
            "decision": "GO" if all(value < request["decision_policy"]["go_ratio"] for value in ratios.values()) else "NO-GO",
            "comparison": "Blocked complete cost versus the faster scalar schedule on each frozen held-out shape."}


def run(arguments):
    out = arguments.out.resolve()
    require(not out.exists(), "The output directory must be new.")
    out.mkdir(parents=True)
    storage = Storage(out, arguments.max_storage_mib * MAX_JSON)
    report = {"schema": 1, "profile": PROFILE, "outcome": "unverified", "passed": False, "host": host(), "entries": [],
              "performance_decision": "INCONCLUSIVE",
              "controls": [], "rounds": [], "instrumentation": [], "hardware_traffic": {"outcome": "unavailable", "detail": "No hardware traffic counter runs in this profile."},
              "trust_boundary": "Bounded schedule and resource checks plus finite numeric observations. No universal theorem or physical cache-residency claim."}
    report["memory"] = {"native_payload_limit": 16 * MAX_JSON, "symbolic_state_units_limit": 65536,
                        "compiler_rss": "unavailable", "scope": "Allocation payload and bounded checker state, not process RSS or an OS security boundary."}
    started = time.perf_counter_ns()
    try:
        require(os.name == "posix" and sys.byteorder == "little", "The native profile needs a little-endian POSIX host.", "unsupported")
        limits = {"max_nodes": arguments.max_plan_nodes, "max_steps": arguments.max_model_steps, "timeout_seconds": arguments.timeout_seconds,
                  "retained_bytes": arguments.max_storage_mib * MAX_JSON, "native_data_bytes": 16 * MAX_JSON, "input_bytes": MAX_JSON}
        request = load(arguments.replay / "request.json") if arguments.replay else load(arguments.request) if arguments.request else default_request(limits, arguments.samples, arguments.batch)
        validate_request(request)
        limits = request["limits"]
        storage.limit = min(storage.limit, limits["retained_bytes"])
        report["request"] = request
        report["limits"] = limits
        report["parsing_ns"] = time.perf_counter_ns() - started
        request_path = storage.save("request.json", request)
        if arguments.replay:
            entries, compiler = replay_entries(storage, arguments.replay.resolve(), request, limits)
            report["replay_of"] = str(arguments.replay.resolve())
        else:
            retain_checker(storage)
            compiler = identify_compiler(arguments.cc, storage, limits["timeout_seconds"])
            revision = execute(["git", "rev-parse", "HEAD"], ROOT, limits["timeout_seconds"])
            report["repository_base_revision"] = revision
            entries = []
            for workload in request["workloads"]:
                for plan in workload["plans"]:
                    entries.append(build_entry(storage, workload, plan, compiler, limits, request_path))
                    report["entries"] = entries
        report["compiler"], report["entries"] = compiler, entries
        report["environment"] = {name: os.environ.get(name) for name in ("PATH", "SDKROOT", "DEVELOPER_DIR", "CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "DYLD_LIBRARY_PATH", "LD_LIBRARY_PATH")}
        report["controls"] = schedule_controls(storage, limits)
        by_id = {item["id"]: item for item in request["workloads"]}
        report["controls"].extend(substitution_controls(storage, entries[0], by_id[entries[0]["id"]], limits))
        rounds = report["rounds"]
        for workload in request["workloads"]:
            selected = [entry for entry in entries if entry["id"] == workload["id"]]
            for mode in ("cold", "reused"):
                for index in range(request["samples"]):
                    ordered = selected[index % 3:] + selected[:index % 3]
                    for entry in ordered:
                        label = f"observations/{workload['id']}/{mode}/{index:04}-{entry['variant']}"
                        observed = native_observation(storage, entry, workload, mode, label, 1, request["batch"], limits)
                        rounds.append({"id": workload["id"], "variant": entry["variant"], "mode": mode, "round": index, "observation": observed})
            for entry in selected:
                for mode in ("cold", "reused"):
                    observed = native_observation(storage, entry, workload, mode, f"instrumentation/{workload['id']}/{mode}-{entry['variant']}", 1, 1, limits, True)
                    report["instrumentation"].append({"id": workload["id"], "variant": entry["variant"], "mode": mode, "observation": observed})
        report["timing"] = timing_summary(entries, rounds, request, report["parsing_ns"])
        report["performance_decision"] = report["timing"]["decision"]
        report.update(outcome="pass", passed=True, detail="The bounded schedules, resource models, native outputs, and negative controls satisfy the frozen profile.")
    except (Problem, model.ModelError) as error:
        report.update(outcome=error.outcome, passed=False, detail=str(error))
        control_path = out / "controls/schedule.json"
        if not report["controls"] and control_path.is_file():
            report["controls"] = load(control_path)["results"]
    except RecursionError:
        report.update(outcome="exhausted", passed=False, detail="The JSON or AST depth exceeds the parser bound.")
    except (OSError, ValueError, KeyError, TypeError, OverflowError) as error:
        report.update(outcome="invalid", passed=False, detail=str(error))
    report["complete_experiment_ns"] = time.perf_counter_ns() - started
    report_bytes = encoded(report)
    reserve = min(4 * MAX_JSON, storage.limit // 4)
    if len(report_bytes) > reserve // 2:
        report = {"schema": 1, "profile": PROFILE, "outcome": "exhausted", "passed": False,
                  "performance_decision": "INCONCLUSIVE",
                  "detail": "The complete report exceeds its retained byte budget. Raw observations remain in their named files.",
                  "complete_experiment_ns": time.perf_counter_ns() - started}
        report_bytes = encoded(report)
    (out / "report.json").write_bytes(report_bytes)
    files = [{"path": str(path.relative_to(out)), "sha256": digest(path)} for path in sorted(out.rglob("*")) if path.is_file() and path.name != "bundle.json"]
    (out / "bundle.json").write_bytes(encoded({"schema": 1, "profile": PROFILE, "files": files}))
    print("Matrix qualification:", report["outcome"])
    if "timing" in report:
        print("Frozen performance decision:", report["timing"]["decision"])
    print("Report:", out / "report.json")
    return 0 if report["passed"] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--replay", type=Path)
    choice.add_argument("--request", type=Path)
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--batch", type=int, default=101)
    parser.add_argument("--timeout-seconds", type=int, default=30)
    parser.add_argument("--max-storage-mib", type=int, default=16)
    parser.add_argument("--max-model-steps", type=int, default=200000)
    parser.add_argument("--max-plan-nodes", type=int, default=4096)
    arguments = parser.parse_args()
    if not 1 <= arguments.max_storage_mib <= 64:
        parser.error("The retained output budget must be from one through 64 MiB.")
    try:
        return run(arguments)
    except Problem as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())

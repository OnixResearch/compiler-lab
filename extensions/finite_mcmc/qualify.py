#!/usr/bin/env python3
"""Check exact finite Gibbs programs, execute seeded traces, and retain replay evidence."""

import argparse
import copy
import errno
from fractions import Fraction
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import signal
import sys
import time

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parent))
from fursoy_runtime import digest, execute
from finite_mcmc import oracle, program
from finite_mcmc.profile import (
    Budget, DEFAULT_LIMITS, NUMERIC_PROFILE, PROFILE, RNG_PROFILE, Problem,
    canonical, fields, fraction, identifier, identity, integer, json_ready,
    model_identity, require, topology_identity, validate_limits, validate_model,
)

FILES = ("qualify.py", "profile.py", "oracle.py", "program.py", "corpus.json")
MAX_JSON = 1048576
CASE_FIELDS = {"id", "model", "phases", "ir", "plan", "initial"}
WRAPPER = """import json,os,resource,sys
try:
    resource.setrlimit(resource.RLIMIT_FSIZE,(int(sys.argv[1]),int(sys.argv[1])))
    os.execv(sys.argv[3],sys.argv[3:])
except (OSError,ValueError) as error:
    with open(sys.argv[2],"w") as stream:
        json.dump({"launcher_error":str(error)},stream)
    sys.exit(125)
"""


def encoded(value):
    return (json.dumps(json_ready(value), indent=2, allow_nan=False) + "\n").encode()


def load(path, maximum=MAX_JSON):
    require(path.is_file(), f"The retained JSON input is absent: {path}")
    require(path.stat().st_size <= maximum, f"The JSON byte budget is exhausted: {path}", "exhausted")
    return json.loads(path.read_text(encoding="utf-8"),
                      parse_constant=lambda value: (_ for _ in ()).throw(ValueError(value)))


class Storage:
    def __init__(self, root, limits):
        self.root, self.limits = root, limits
        self.reserve = min(MAX_JSON, limits["retained_bytes"] // 4)

    def used(self):
        return sum(path.stat().st_size for path in self.root.rglob("*") if path.is_file())

    def remaining(self, extra=()):
        paths = {str(path.relative_to(self.root)) for path in self.root.rglob("*")
                 if path.is_file() and path.name not in ("report.json", "bundle.json")}
        paths.update(extra)
        paths.add("report.json")
        manifest = {"schema": 1, "profile": PROFILE,
                    "files": [{"path": name, "sha256": "0" * 64} for name in sorted(paths)]}
        return self.limits["retained_bytes"] - self.used() - self.reserve - len(encoded(manifest))

    def admit_files(self, count):
        require(sum(path.is_file() for path in self.root.rglob("*")) + count + 2 <= self.limits["max_files"],
                "The retained file inventory budget is exhausted.", "exhausted", "storage")

    def put(self, relative, data):
        path = self.root / relative
        if not path.exists():
            self.admit_files(1)
        old = path.stat().st_size if path.exists() else 0
        require(len(data) - old <= self.remaining([str(Path(relative))]),
                "The retained output budget is exhausted.", "exhausted", "storage")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def save(self, relative, value):
        return self.put(relative, encoded(value))

    def copy(self, path, relative):
        return self.put(relative, path.read_bytes())


def default_request(limits, seed=None, sweeps=None):
    corpus = load(ROOT / "corpus.json")
    cases = []
    for item in corpus["models"]:
        for order in item["orders"]:
            cases.append({"id": item["id"] + "-" + order["id"], "model": copy.deepcopy(item["model"]),
                          "phases": copy.deepcopy(order["phases"]), "ir": None, "plan": None, "initial": None})
    return {"schema": 1, "profile": PROFILE, "rng_profile": RNG_PROFILE, "limits": limits,
            "seed": corpus["seed"] if seed is None else seed,
            "sweeps": corpus["sweeps"] if sweeps is None else sweeps, "cases": cases}


def validate_request(request):
    fields(request, {"schema", "profile", "rng_profile", "limits", "seed", "sweeps", "cases"}, "request")
    require(type(request["schema"]) is int and request["schema"] == 1, "The request schema must be one.")
    require(request["profile"] == PROFILE and request["rng_profile"] == RNG_PROFILE,
            "The request uses an unsupported reference or random profile.", "unsupported")
    require(type(request["limits"]) is dict and set(request["limits"]) == set(DEFAULT_LIMITS),
            "The request must declare every explicit budget.")
    limits = validate_limits(request["limits"])
    integer(request["seed"], "seed")
    integer(request["sweeps"], "sweeps", 1)
    require(type(request["cases"]) is list and 1 <= len(request["cases"]) <= 32,
            "The request needs one through 32 planned cases.")
    seen = set()
    for case in request["cases"]:
        fields(case, CASE_FIELDS, "case")
        name = identifier(case["id"], "case")
        require(name not in seen, "The request repeats a case identity.")
        seen.add(name)
    return limits


def bindings(storage, paths):
    return [{"path": str(path.relative_to(storage.root)), "sha256": digest(path)} for path in paths]


def verify_bindings(root, records, byte_limit):
    require(type(records) is list and records, "The observation lacks artifact bindings.", stage="binding")
    seen, paths, total = set(), [], 0
    for item in records:
        fields(item, {"path", "sha256"}, "artifact binding", "binding")
        require(type(item["path"]) is str, "An artifact path is not a string.", stage="binding")
        relative = Path(item["path"])
        require(not relative.is_absolute() and ".." not in relative.parts and relative.parts
                and item["path"] not in seen, "An artifact path is unsafe or repeated.", stage="binding")
        seen.add(item["path"])
        path = root / relative
        require(path.is_file() and not path.is_symlink()
                and all(not parent.is_symlink() for parent in path.parents if parent != root.parent),
                "An artifact is absent or uses a symbolic link.", stage="binding")
        total += path.stat().st_size
        require(total <= byte_limit, "The retained artifact byte budget is exhausted.", "exhausted", "binding")
        paths.append((path, item["sha256"]))
    for path, expected in paths:
        require(digest(path) == expected, f"An artifact digest differs: {path.relative_to(root)}", stage="binding")


def verify_bundle(previous, limits):
    manifest = load(previous / "bundle.json", min(MAX_JSON, limits["retained_bytes"]))
    fields(manifest, {"schema", "profile", "files"}, "bundle")
    require(type(manifest["schema"]) is int and manifest["schema"] == 1 and manifest["profile"] == PROFILE,
            "The retained bundle uses an unsupported profile.", "unsupported")
    require(type(manifest["files"]) is list and len(manifest["files"]) + 1 <= limits["max_files"],
            "The retained file inventory budget is exhausted.", "exhausted")
    verify_bindings(previous, manifest["files"],
                    limits["retained_bytes"] - (previous / "bundle.json").stat().st_size)
    actual = {str(path.relative_to(previous)) for path in previous.rglob("*") if path.is_file() and path.name != "bundle.json"}
    require(actual == {item["path"] for item in manifest["files"]}, "The retained inventory omits or adds an artifact.", stage="binding")
    return manifest


def retain_checker(storage, previous=None):
    for name in FILES:
        source = ROOT / name
        if previous is not None:
            require(digest(source) == digest(previous / "inputs/finite_mcmc" / name),
                    "Use the retained checker revision for replay.", stage="binding")
        storage.copy(source, "inputs/finite_mcmc/" + name)
    helper = ROOT.parent / "fursoy_runtime.py"
    if previous is not None:
        require(digest(helper) == digest(previous / "inputs/fursoy_runtime.py"),
                "The shared process helper revision differs.", stage="binding")
    storage.copy(helper, "inputs/fursoy_runtime.py")


def identify_python(selected, storage, timeout):
    executable = shutil.which(selected)
    require(executable is not None, f"The selected Python interpreter is absent: {selected}", "unavailable", "tools")
    path = Path(executable).resolve()
    observation = execute([str(path), "-I", "--version"], storage.root, timeout)
    storage.save("python-version.json", observation)
    require(observation["status"] != "timeout", "The Python identity command reached its deadline.", "timeout", "tools")
    require(observation["status"] == "success", "The Python identity command did not complete.", "unavailable", "tools")
    return {"path": str(path), "sha256": digest(path), "version": observation}


def bounded_worker(storage, tool, request_path, result_path, label, limits):
    storage.admit_files(4)
    remaining = storage.remaining([str(result_path.relative_to(storage.root)),
                                   label + "-process.json", label + "-launch-error.json"]) - 32768
    require(remaining >= 4096, "The interpreter output budget is exhausted.", "exhausted", "storage")
    launch_error = storage.root / (label + "-launch-error.json")
    launch_error.parent.mkdir(parents=True, exist_ok=True)
    command = [tool["path"], "-I", "-B", str(storage.root / "inputs/finite_mcmc/qualify.py"),
               "--worker", str(request_path), str(result_path), str(remaining)]
    wrapped = [sys.executable, "-I", "-B", "-c", WRAPPER, str(remaining), str(launch_error), *command]
    observed = execute(wrapped, storage.root, limits["timeout_seconds"])
    observed["subject_arguments"] = command
    code = observed["exit_code"]
    observed["signal"] = -code if code is not None and code < 0 else None
    if launch_error.is_file():
        observed["launcher"] = load(launch_error)
    storage.save(label + "-process.json", observed)
    require(observed["status"] != "timeout", "The reference interpreter reached its command deadline.", "timeout", "execution")
    require("launcher" not in observed and observed["status"] != "harness_error",
            "The reference interpreter could not start.", "harness_error", "execution")
    if not result_path.is_file():
        outcome = "exhausted" if observed["signal"] == signal.SIGXFSZ else "harness_error"
        raise Problem(outcome, "The reference interpreter did not retain its result.", "execution")
    result = load(result_path, limits["retained_bytes"])
    fields(result, {"schema", "profile", "outcome", "detail", "stage", "observation", "runtime"}, "interpreter result", "execution")
    require(type(result["schema"]) is int and result["schema"] == 1 and result["profile"] == PROFILE,
            "The interpreter result uses another profile.", stage="execution")
    if result["outcome"] != "pass":
        require(result["outcome"] in ("invalid", "unsupported", "exhausted", "timeout", "fail", "harness_error"),
                "The interpreter result uses an unknown outcome.", stage="execution")
        raise Problem(result["outcome"], result["detail"], result["stage"])
    require(observed["status"] == "success" and observed["exit_code"] == 0,
            "A producer success field cannot override process failure.", "harness_error", "execution")
    require(result["runtime"]["executable_sha256"] == tool["sha256"],
            "The executed interpreter differs from its selected identity.", stage="binding")
    return observed, result["observation"]


def check_random(mapping, probabilities, seed, sweep, phase, target, domain, budget):
    stage = "execution"
    require(type(mapping) is dict and mapping.get("rng_profile") == RNG_PROFILE,
            "A random observation uses another mapping profile.", stage=stage)
    denominator = 1
    for value in probabilities:
        denominator = int(budget.rational(math.lcm(denominator, value.denominator), stage))
    weights = [int(budget.rational(value.numerator * (denominator // value.denominator), stage)) for value in probabilities]
    total = sum(weights)
    bits = (total - 1).bit_length()
    width = (bits + 7) // 8
    require(mapping.get("integer_weights") == weights and mapping.get("total_weight") == total
            and mapping.get("bit_width") == bits and mapping.get("byte_width") == width,
            "The random intervals differ from the independent conditional.", "fail", stage)
    attempts = mapping.get("attempts")
    require(type(attempts) is list and 1 <= len(attempts) <= budget.limits["max_trace_steps"],
            "The random proposal record is incomplete or exceeds its bound.", stage=stage)
    selected = None
    for attempt, record in enumerate(attempts):
        budget.tick(stage=stage)
        require(type(record) is dict and record.get("attempt") == attempt,
                "A random rejection index differs from its declared order.", "fail", stage)
        blocks, data = [], bytearray()
        for block in range((width + 31) // 32):
            key = {"rng_profile": RNG_PROFILE, "seed": seed, "sweep": sweep, "phase": phase,
                   "variable": target, "attempt": attempt, "block": block}
            raw = hashlib.sha256(b"compiler-lab-finite-gibbs-v1\x00" + canonical(key)).digest()
            data.extend(raw)
            blocks.append({"block": block, "key": key, "sha256": raw.hex()})
        proposal = int.from_bytes(data[:width], "big") & ((1 << bits) - 1)
        accepted = proposal < total
        require(record.get("blocks") == blocks and type(record.get("proposal")) is int
                and record["proposal"] == proposal and type(record.get("accepted")) is bool
                and record["accepted"] == accepted and accepted == (attempt == len(attempts) - 1),
                "A retained random proposal differs from the exact indexed mapping.", "fail", stage)
        if accepted:
            cumulative = 0
            for index, weight in enumerate(weights):
                cumulative += weight
                if proposal < cumulative:
                    selected = index
                    break
            require(mapping.get("accepted_integer") == proposal, "The accepted random integer differs.", "fail", stage)
    require(type(mapping.get("selected_index")) is int and mapping["selected_index"] == selected
            and mapping.get("selected_label") == domain[selected],
            "The observed categorical choice differs from the independent random interval.", "fail", stage)
    return selected


def check_trace(model, plan, reference, observed, seed, sweeps, initial, limits):
    budget = Budget(limits)
    metadata = validate_model(model, budget)
    names, positions = metadata["variables"], metadata["indices"]
    require(type(observed) is dict and observed.get("schema") == 1 and observed.get("rng_profile") == RNG_PROFILE
            and observed.get("seed") == seed and observed.get("sweeps") == sweeps,
            "The interpreter observation differs from its requested random protocol.", "fail", "execution")
    state = list(reference["states"][0] if initial is None else initial)
    require(state in reference["states"] and observed.get("initial") == state,
            "The interpreter initial state differs from the admitted assignment.", "fail", "execution")
    trace = observed.get("trace")
    phases = plan["phases"]
    require(type(trace) is list and len(trace) == sweeps * len(phases),
            "The interpreter trace does not cover every requested phase.", "fail", "execution")
    versions = {name: 0 for name in names}
    cache, cache_versions = list(state), dict(versions)
    state_positions = {tuple(value): index for index, value in enumerate(reference["states"])}
    draws, rejections = 0, 0
    for ordinal, row in enumerate(trace):
        budget.tick(stage="execution")
        phase, sweep = phases[ordinal % len(phases)], ordinal // len(phases)
        labels = {name: metadata["domains"][name][state[positions[name]]] for name in names}
        require(type(row) is dict and type(row.get("sweep")) is int and type(row.get("phase")) is int
                and row["sweep"] == sweep and row["phase"] == phase["id"]
                and row.get("before") == labels and row.get("source_versions") == versions,
                "A phase observation differs from its committed source state.", "fail", "execution")
        expected_reads, expected_conditionals, pending, effects, operations = {}, {}, {}, [], []
        reference_row = state_positions[tuple(state)]
        for operation in phase["operations"]:
            budget.tick(stage="execution")
            if operation["op"] == "snapshot":
                refreshed = {}
                for name in operation["reads"]:
                    cache[positions[name]] = state[positions[name]]
                    cache_versions[name] = versions[name]
                    refreshed[name] = {"label": metadata["domains"][name][cache[positions[name]]], "source_version": versions[name]}
                operations.append({"op": "snapshot", "reads": refreshed})
            elif operation["op"] == "draw":
                target = operation["target"]
                reads = {name for factor in model["factors"] if target in factor["scope"] for name in factor["scope"] if name != target}
                expected_reads[target] = {}
                for name in names:
                    if name in reads:
                        require(cache_versions[name] == versions[name], "The observed draw reads a stale neighbor.", "fail", "execution")
                        expected_reads[target][name] = {"label": metadata["domains"][name][cache[positions[name]]],
                                                        "cached_version": cache_versions[name], "source_version": versions[name]}
                probabilities = reference["conditionals"][target][reference_row]
                actual = row.get("conditionals", {}).get(target)
                require(type(actual) is list and [fraction(value, budget, stage="execution") for value in actual] == probabilities,
                        "A runtime conditional differs from the independent original-table oracle.", "fail", "execution")
                expected_conditionals[target] = json_ready(probabilities)
                mapping = row.get("random_mapping", {}).get(target)
                chosen = check_random(mapping, probabilities, seed, sweep, phase["id"], target, metadata["domains"][target], budget)
                pending[target] = chosen
                rejections += len(mapping["attempts"]) - 1
                draws += 1
                operations.append({"op": "draw", "target": target, "chosen_index": chosen, "chosen_label": metadata["domains"][target][chosen]})
            else:
                for name in operation["writes"]:
                    position = positions[name]
                    effects.append({"target": name, "before": metadata["domains"][name][state[position]],
                                    "after": metadata["domains"][name][pending[name]],
                                    "version_before": versions[name], "version_after": versions[name] + 1})
                for name in operation["writes"]:
                    state[positions[name]] = pending[name]
                    versions[name] += 1
                operations.append({"op": "commit", "writes": list(operation["writes"])})
        expected_pending = {name: {"index": value, "label": metadata["domains"][name][value]} for name, value in pending.items()}
        after = {name: metadata["domains"][name][state[positions[name]]] for name in names}
        require(row.get("cached_reads") == expected_reads and row.get("conditionals") == expected_conditionals
                and row.get("pending_updates") == expected_pending and row.get("commit_effects") == effects
                and row.get("operations") == operations and row.get("after") == after,
                "The runtime phase differs from its checked snapshot, draw, or commit protocol.", "fail", "execution")
    require(observed.get("final") == state, "The final labels differ from the complete phase trace.", "fail", "execution")
    return {"outcome": "pass", "phases": len(trace), "draws": draws, "random_rejections": rejections,
            "conditional_source": "independent-original-table-oracle", "budget": budget.summary()}


def qualify_case(storage, case, limits, tool, seed, sweeps, retained=None):
    prefix = "cases/" + case["id"]
    entry = {"id": case["id"], "outcome": "unverified", "checks": [], "artifacts": {}, "bindings": []}
    started, budget = time.perf_counter_ns(), Budget(limits)
    try:
        model_path = storage.save(prefix + "/model.json", case["model"])
        if retained is None:
            ir = case["ir"] if case["ir"] is not None else program.compile_program(case["model"], budget)
            plan = case["plan"] if case["plan"] is not None else program.make_plan(case["model"], case["phases"], budget)
        else:
            verify_bindings(retained[0], retained[1]["bindings"], limits["retained_bytes"])
            ir = load(retained[0] / retained[1]["artifacts"]["ir"])
            plan = load(retained[0] / retained[1]["artifacts"]["plan"])
        ir_path, plan_path = storage.save(prefix + "/ir.json", ir), storage.save(prefix + "/plan.json", plan)
        reference = oracle.enumerate_model(case["model"], budget)
        oracle_path = storage.save(prefix + "/oracle.json", reference)
        conditional = program.check_program(case["model"], ir, reference, budget)
        entry["checks"].append({"stage": "conditional", "result": conditional})
        schedule = program.check_plan(case["model"], ir, plan, budget)
        entry["checks"].append({"stage": "plan", "result": schedule})
        if case["phases"] is not None:
            require([phase["targets"] for phase in plan["phases"]] == case["phases"],
                    "The phase plan differs from its declared phase proposal.", "fail", "plan")
        transitions = program.build_transitions(case["model"], ir, plan, reference["states"], budget)
        matrices_path = storage.save(prefix + "/transitions.json", transitions)
        phase_checks = [oracle.check_transition(reference["target"], matrix, budget) for matrix in transitions["phases"]]
        sweep_check = oracle.check_transition(reference["target"], transitions["sweep"], budget)
        require(sweep_check["reachability"]["passed"] and sweep_check["aperiodicity"]["passed"],
                "The full-sweep support lacks the declared convergence conditions.", "fail", "convergence")
        entry["checks"].append({"stage": "transition", "phases": phase_checks, "sweep": sweep_check})
        graph = {name: [other for other in validate_model(case["model"], budget)["variables"]
                        if other != name and any(name in factor["scope"] and other in factor["scope"] for factor in case["model"]["factors"])]
                 for name in reference["conditionals"]}
        graph_path = storage.save(prefix + "/dependency-graph.json", graph)
        worker_request = {"schema": 1, "profile": PROFILE, "model": case["model"], "ir": ir, "plan": plan,
                          "seed": seed, "sweeps": sweeps, "initial": case["initial"], "limits": limits}
        worker_path = storage.save(prefix + "/interpreter-request.json", worker_request)
        paths = [model_path, ir_path, plan_path, oracle_path, matrices_path, graph_path, worker_path]
        entry["bindings"] = bindings(storage, paths)
        entry["artifacts"] = {name: str(path.relative_to(storage.root)) for name, path in
                              (("model", model_path), ("ir", ir_path), ("plan", plan_path), ("oracle", oracle_path),
                               ("transitions", matrices_path), ("dependency_graph", graph_path), ("interpreter_request", worker_path))}
        entry["model_sha256"], entry["topology_sha256"] = model_identity(case["model"]), topology_identity(case["model"])
        entry["ir_sha256"], entry["plan_sha256"] = identity(ir), identity(plan)
        entry["seed"], entry["sweeps"] = seed, sweeps
        if retained is not None:
            require(entry["model_sha256"] == retained[1]["model_sha256"]
                    and entry["ir_sha256"] == retained[1]["ir_sha256"]
                    and entry["plan_sha256"] == retained[1]["plan_sha256"]
                    and seed == retained[1]["seed"] and sweeps == retained[1]["sweeps"],
                    "A replay changed its admitted model, program, plan, or random protocol.", stage="binding")
        verify_bindings(storage.root, entry["bindings"], limits["retained_bytes"])
        require(digest(Path(tool["path"])) == tool["sha256"], "The Python executable changed after identity admission.", stage="binding")
        result_path = storage.root / (prefix + "/interpreter-result.json")
        process, observed = bounded_worker(storage, tool, worker_path, result_path, prefix + "/interpreter", limits)
        trace_check = check_trace(case["model"], plan, reference, observed, seed, sweeps, case["initial"], limits)
        entry["checks"].append({"stage": "execution", "result": trace_check})
        trace_path = storage.save(prefix + "/trace.json", observed)
        entry["artifacts"]["trace"] = str(trace_path.relative_to(storage.root))
        entry["bindings"].extend(bindings(storage, [trace_path, result_path]))
        if retained is not None:
            old_trace = load(retained[0] / retained[1]["artifacts"]["trace"], limits["retained_bytes"])
            require(observed == old_trace, "An identical schedule and random mapping changed its retained trajectory.", "fail", "replay")
        entry.update(outcome="pass", detail="Every finite conditional, phase matrix, sweep invariant, and seeded interpreter observation satisfies the frozen profile.",
                     states=len(reference["states"]), budget=budget.summary(), process=process)
    except Problem as error:
        entry.update(outcome=error.outcome, stage=error.stage, detail=str(error), budget=budget.summary())
    except (OSError, ValueError, KeyError, TypeError, OverflowError, IndexError) as error:
        entry.update(outcome="invalid", stage="admission", detail=str(error), budget=budget.summary())
    entry["elapsed_ns"] = time.perf_counter_ns() - started
    storage.save(prefix + "/case-report.json", entry)
    return entry


def rejection_controls(storage, limits, results):
    corpus = load(ROOT / "corpus.json")
    base_model = copy.deepcopy(corpus["models"][0]["model"])
    try:
        base_ir = program.compile_program(base_model, Budget(limits))
        base_plan = program.make_plan(base_model, budget=Budget(limits))
        base_oracle = oracle.enumerate_model(base_model, Budget(limits))
    except Problem as error:
        results.append({"name": "control-population", "outcome": error.outcome, "stage": error.stage, "detail": str(error), "matched": False})
        storage.save("controls/results.json", results)
        return
    variants = []
    for name in ("wrong-factor-scope", "wrong-factor-index", "omitted-factor", "swapped-labels", "missing-update", "changed-update-rule"):
        changed = copy.deepcopy(base_ir)
        update = changed["updates"][0]
        term = next(item for item in update["expression"]["terms"] if len(item["scope"]) == 2)
        if name == "wrong-factor-scope":
            term["scope"].reverse()
        elif name == "wrong-factor-index":
            term["strides"][0] += 1
        elif name == "omitted-factor":
            update["expression"]["terms"].remove(term)
        elif name == "swapped-labels":
            update["domain"].reverse()
        elif name == "missing-update":
            changed["updates"].pop()
        else:
            update["expression"]["op"] = "unnormalized_products"
        variants.append((name, base_model, changed, base_plan, "program", "fail"))
    coupled = copy.deepcopy(base_plan)
    names = [item["target"] for item in base_ir["updates"]]
    coupled["phases"] = [{"id": 0, "targets": names,
                          "operations": [{"op": "snapshot", "reads": names}]
                          + [{"op": "draw", "target": name} for name in names]
                          + [{"op": "commit", "writes": names}]}]
    variants.append(("same-phase-coupling", base_model, base_ir, coupled, "plan", "fail"))
    stale = copy.deepcopy(base_plan)
    stale["phases"][1]["operations"][0]["reads"] = []
    variants.append(("stale-neighbor", base_model, base_ir, stale, "plan", "fail"))
    early = copy.deepcopy(base_plan)
    early["phases"][0]["operations"].insert(1, early["phases"][0]["operations"].pop())
    variants.append(("misplaced-commit", base_model, base_ir, early, "plan", "fail"))
    missing = copy.deepcopy(base_plan)
    missing["phases"].pop()
    variants.append(("missing-phase-update", base_model, base_ir, missing, "plan", "fail"))
    for name in ("changed-topology", "changed-factor-values", "changed-domain-order", "changed-parameter-version", "changed-numeric-profile"):
        changed = copy.deepcopy(base_model)
        if name == "changed-topology":
            changed["factors"][-1]["scope"].reverse()
        elif name == "changed-factor-values":
            changed["factors"][0]["table"][0][0] += 1
        elif name == "changed-domain-order":
            changed["variables"][0]["domain"].reverse()
        elif name == "changed-parameter-version":
            changed["parameter_version"] = "v2"
        else:
            changed["numeric_profile"] = "float-v1"
        variants.append((name, changed, base_ir, base_plan, "admission" if name == "changed-numeric-profile" else "program",
                         "unsupported" if name == "changed-numeric-profile" else "fail"))
    conditioned = copy.deepcopy(corpus["models"][-1]["model"])
    conditioned_ir = program.compile_program(conditioned, Budget(limits))
    conditioned_plan = program.make_plan(conditioned, budget=Budget(limits))
    evidence_name = next(iter(conditioned["evidence"]))
    labels = next(item["domain"] for item in conditioned["variables"] if item["id"] == evidence_name)
    conditioned["evidence"][evidence_name] = next(label for label in labels if label != conditioned["evidence"][evidence_name])
    variants.append(("changed-evidence", conditioned, conditioned_ir, conditioned_plan, "program", "fail"))
    for name, model, ir, plan, stage, outcome in variants:
        storage.save("controls/" + name + ".json", {"model": model, "ir": ir, "plan": plan})
        try:
            b = Budget(limits)
            expected = oracle.enumerate_model(model, b)
            program.check_program(model, ir, expected, b)
            program.check_plan(model, ir, plan, b)
        except Problem as error:
            results.append({"name": name, "expected_outcome": outcome, "expected_stage": stage,
                            "outcome": error.outcome, "stage": error.stage, "detail": str(error),
                            "matched": error.outcome == outcome and error.stage == stage})
        else:
            results.append({"name": name, "outcome": "pass", "stage": stage, "matched": False})
        storage.save("controls/results.json", results)
    wrong = [[Fraction(1 if column == 0 else 0) for column in range(len(base_oracle["states"]))] for _ in base_oracle["states"]]
    storage.save("controls/wrong-stationary-distribution.json", {"target": base_oracle["target"], "matrix": wrong})
    try:
        oracle.check_transition(base_oracle["target"], wrong, Budget(limits))
    except Problem as error:
        results.append({"name": "wrong-stationary-distribution", "outcome": error.outcome, "stage": error.stage,
                        "detail": str(error), "matched": error.outcome == "fail" and error.stage == "stationarity"})
    else:
        results.append({"name": "wrong-stationary-distribution", "outcome": "pass", "matched": False})
    storage.save("controls/results.json", results)
    name = "topology-plan-reuse-with-new-evidence"
    try:
        changed = copy.deepcopy(base_model)
        changed["factors"][0]["table"][0][0] += 1
        new_ir = program.compile_program(changed, Budget(limits))
        reuse = program.check_plan(changed, new_ir, base_plan, Budget(limits))
        fresh = oracle.enumerate_model(changed, Budget(limits))
        program.check_program(changed, new_ir, fresh, Budget(limits))
        matrices = program.build_transitions(changed, new_ir, base_plan, fresh["states"], Budget(limits))
        stationary = oracle.check_transition(fresh["target"], matrices["sweep"], Budget(limits))
        storage.save("controls/topology-plan-reuse.json", {"old_model_sha256": model_identity(base_model), "model": changed,
                     "ir": new_ir, "plan": base_plan, "oracle": fresh, "transition": matrices, "plan_check": reuse, "stationarity": stationary})
    except Problem as error:
        results.append({"name": name, "expected_outcome": "pass", "outcome": error.outcome, "stage": error.stage,
                        "matched": False, "detail": str(error)})
    else:
        results.append({"name": name, "expected_outcome": "pass", "outcome": "pass", "matched": True,
                        "topology_sha256": topology_identity(changed), "old_model_sha256": model_identity(base_model),
                        "model_sha256": model_identity(changed)})
    storage.save("controls/results.json", results)


def substitution_controls(storage, entry, results):
    start = len(results)
    for name in ("model", "ir", "plan", "trace"):
        original = storage.root / entry["artifacts"][name]
        changed = storage.copy(original, "controls/substituted-" + name + ".json")
        storage.put(str(changed.relative_to(storage.root)), changed.read_bytes() + b"\n")
        record = {"path": str(changed.relative_to(storage.root)), "sha256": digest(original)}
        try:
            verify_bindings(storage.root, [record], storage.limits["retained_bytes"])
        except Problem as error:
            results.append({"name": "substituted-" + name, "outcome": error.outcome, "stage": error.stage,
                            "matched": error.outcome == "invalid" and error.stage == "binding", "detail": str(error)})
        else:
            results.append({"name": "substituted-" + name, "outcome": "pass", "matched": False})
        storage.save("controls/substitution.json", results[start:])


def worker(request_path, result_path, byte_limit):
    result = {"schema": 1, "profile": PROFILE, "outcome": "unverified", "detail": None, "stage": "execution", "observation": None,
              "runtime": {"path": sys.executable, "version": sys.version, "executable_sha256": digest(Path(sys.executable).resolve())}}
    try:
        integer(byte_limit, "worker output bytes", 4096, 67108864)
        request = load(request_path)
        fields(request, {"schema", "profile", "model", "ir", "plan", "seed", "sweeps", "initial", "limits"}, "interpreter request")
        require(request["schema"] == 1 and request["profile"] == PROFILE, "The interpreter request uses another profile.", "unsupported")
        result["observation"] = program.interpret(request["model"], request["ir"], request["plan"], request["seed"],
                                                  request["sweeps"], request["initial"], Budget(request["limits"]))
        result.update(outcome="pass", detail="The bounded seeded reference interpreter completed its requested phase protocol.")
    except Problem as error:
        result.update(outcome=error.outcome, detail=str(error), stage=error.stage)
    except OSError as error:
        result.update(outcome="exhausted" if error.errno in (errno.ENOSPC, errno.EFBIG) else "harness_error", detail=str(error))
    except (ValueError, KeyError, TypeError, IndexError, OverflowError, RecursionError) as error:
        result.update(outcome="invalid", detail=str(error))
    raw = encoded(result)
    if len(raw) > byte_limit:
        result.update(outcome="exhausted", stage="storage", observation=None,
                      detail="The interpreter result exceeds its retained byte allowance.")
        raw = encoded(result)
    require(len(raw) <= byte_limit, "The interpreter receipt exceeds its byte allowance.", "exhausted", "storage")
    result_path.write_bytes(raw)
    print("Reference interpreter:", result["outcome"])
    return 0 if result["outcome"] == "pass" else 1


def run(arguments):
    out = arguments.out.resolve()
    require(not out.exists(), "The output directory must be new.")
    out.mkdir(parents=True)
    initial_limits = validate_limits({"retained_bytes": arguments.max_storage_mib * MAX_JSON,
                                     "max_steps": arguments.max_steps, "max_states": arguments.max_states,
                                     "max_fraction_bits": arguments.max_fraction_bits, "max_matrix_cells": arguments.max_matrix_cells,
                                     "timeout_seconds": arguments.timeout_seconds})
    storage = Storage(out, initial_limits)
    report = {"schema": 1, "profile": PROFILE, "outcome": "unverified", "passed": False, "decision": "INCONCLUSIVE", "cases": [], "controls": [],
              "decision_scope": "Feasibility of the bounded exact reference profile, not sampling speed or a hardware implementation.",
              "compiled_execution": {"outcome": "unavailable", "detail": "This profile executes a Python reference interpreter, not compiled candidate code."},
              "statistical_diagnostics": {"outcome": "unverified", "detail": "Seeded traces do not establish a mixing rate or finite-sample accuracy."},
              "trust_boundary": "Finite exact arithmetic in Python and Fraction. Transition matrices assume independent exact draws. No kernel theorem or pseudorandom independence proof."}
    started = time.perf_counter_ns()
    try:
        require(os.name == "posix", "The timed reference process profile needs a POSIX host.", "unsupported")
        previous = arguments.replay.resolve() if arguments.replay else None
        source = previous / "request.json" if previous else arguments.request
        request = load(source) if source else default_request(initial_limits, arguments.seed, arguments.sweeps)
        limits = validate_request(request)
        input_size = source.stat().st_size if source else len(encoded(request))
        require(input_size <= limits["input_bytes"], "The request input byte budget is exhausted.", "exhausted")
        limits["retained_bytes"] = min(initial_limits["retained_bytes"], limits["retained_bytes"])
        storage = Storage(out, limits)
        if source:
            retained_request = storage.copy(source, "request.json")
            require(load(retained_request, limits["input_bytes"]) == request,
                    "The input request changed before its retained snapshot.", stage="binding")
        else:
            storage.save("request.json", request)
        report["request"], report["limits"] = request, limits
        old = None
        if previous:
            verify_bundle(previous, limits)
            old = load(previous / "report.json", limits["retained_bytes"])
            require(old["outcome"] == "pass" and old["passed"] is True and old["decision"] == "GO" and old["profile"] == PROFILE,
                    "Only a complete bounded qualification can replay.")
            require(old["request"] == request, "The retained request differs from its admitted receipt.", stage="binding")
            report["replay_of"] = str(previous)
        retain_checker(storage, previous)
        tool = identify_python(arguments.python, storage, limits["timeout_seconds"])
        if old:
            require(tool["sha256"] == old["python"]["sha256"], "The Python interpreter identity differs from the retained execution.", "unsupported", "tools")
        report["python"] = tool
        report["repository_base_revision"] = execute(["git", "rev-parse", "HEAD"], ROOT, limits["timeout_seconds"])
        report["environment"] = {name: os.environ.get(name) for name in ("PYTHONPATH", "PYTHONHOME", "PYTHONHASHSEED", "LANG", "LC_ALL")}
        old_cases = {entry["id"]: entry for entry in old["cases"]} if old else {}
        if old:
            require(set(old_cases) == {case["id"] for case in request["cases"]}, "The retained case population differs from the request.", stage="binding")
        for index, case in enumerate(request["cases"]):
            retained = (previous, old_cases[case["id"]]) if previous else None
            entry = qualify_case(storage, case, limits, tool, (request["seed"] + index) & ((1 << 64) - 1), request["sweeps"], retained)
            report["cases"].append(entry)
        rejection_controls(storage, limits, report["controls"])
        passed = [entry for entry in report["cases"] if entry["outcome"] == "pass"]
        if passed:
            substitution_controls(storage, passed[0], report["controls"])
        failed = next((entry for entry in report["cases"] if entry["outcome"] != "pass"), None)
        control = next((item for item in report["controls"] if not item["matched"]), None)
        if failed or control:
            problem = failed or control
            report.update(outcome=problem["outcome"] if problem["outcome"] != "pass" else "fail", detail=problem.get("detail", "A planned control did not reject its fault."))
            report["decision"] = "NO-GO" if report["outcome"] == "fail" else "INCONCLUSIVE"
        else:
            report.update(outcome="pass", passed=True, decision="GO", detail="All finite semantic checks, phase protocols, seeded observations, and declared controls satisfy the reference profile.")
    except Problem as error:
        report.update(outcome=error.outcome, detail=str(error), stage=error.stage)
        report["decision"] = "NO-GO" if error.outcome == "fail" else "INCONCLUSIVE"
    except RecursionError:
        report.update(outcome="exhausted", detail="The JSON depth exceeds the bounded parser profile.")
    except (OSError, ValueError, KeyError, TypeError, OverflowError, IndexError) as error:
        report.update(outcome="invalid", detail=str(error))
    report["elapsed_ns"] = time.perf_counter_ns() - started
    report["requested_cases"] = len(report.get("request", {}).get("cases", []))
    report["passed_cases"] = sum(case["outcome"] == "pass" for case in report["cases"])
    report["failed_cases"] = sum(case["outcome"] == "fail" for case in report["cases"])
    report["incomplete_cases"] = report["requested_cases"] - report["passed_cases"] - report["failed_cases"]
    raw = encoded(report)
    if len(raw) > storage.reserve // 2:
        report = {"schema": 1, "profile": PROFILE, "outcome": "exhausted", "passed": False, "decision": "INCONCLUSIVE",
                  "detail": "The report byte budget is exhausted. Named case artifacts retain partial observations."}
        raw = encoded(report)
    (out / "report.json").write_bytes(raw)
    inventory = [{"path": str(path.relative_to(out)), "sha256": digest(path)} for path in sorted(out.rglob("*")) if path.is_file() and path.name != "bundle.json"]
    (out / "bundle.json").write_bytes(encoded({"schema": 1, "profile": PROFILE, "files": inventory}))
    print("Finite MCMC qualification:", report["outcome"])
    print("Reference feasibility decision:", report["decision"])
    print("Report:", out / "report.json")
    return 0 if report["passed"] else 1


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "--worker":
        return worker(Path(sys.argv[2]), Path(sys.argv[3]), int(sys.argv[4]))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--request", type=Path)
    choice.add_argument("--replay", type=Path)
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--seed", type=int)
    parser.add_argument("--sweeps", type=int)
    parser.add_argument("--max-storage-mib", type=int, default=16)
    parser.add_argument("--max-steps", type=int, default=DEFAULT_LIMITS["max_steps"])
    parser.add_argument("--max-states", type=int, default=256)
    parser.add_argument("--max-fraction-bits", type=int, default=256)
    parser.add_argument("--max-matrix-cells", type=int, default=262144)
    parser.add_argument("--timeout-seconds", type=int, default=30)
    arguments = parser.parse_args()
    try:
        return run(arguments)
    except Problem as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())

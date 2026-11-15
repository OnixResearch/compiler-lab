#!/usr/bin/env python3
"""Check finite tensor lifetimes with independent byte traces and retained replay."""

import argparse
import copy
import errno
import json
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
from tensor_memory import checker, interpreter
from tensor_memory.profile import Budget, DEFAULT_LIMITS, PROFILE, Problem, fields, identifier, identity, integer, require, validate_limits

MAX_JSON = 1048576
FILES = ("qualify.py", "profile.py", "checker.py", "interpreter.py", "corpus.json", "manifest.json")
CASE_FIELDS = {"id", "graph", "plan", "expected", "expected_kinds"}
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
    return (json.dumps(value, indent=2, allow_nan=False) + "\n").encode()


def load(path, maximum=MAX_JSON):
    require(path.is_file(), f"The JSON input is absent: {path}")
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
        names = {str(path.relative_to(self.root)) for path in self.root.rglob("*")
                 if path.is_file() and path != self.root / "bundle.json"}
        names.update(extra)
        names.add("report.json")
        manifest = {"schema": 1, "profile": PROFILE,
                    "files": [{"path": name, "sha256": "0" * 64} for name in sorted(names)]}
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

    def copy(self, source, relative):
        require(source.stat().st_size <= self.limits["retained_bytes"],
                "The source artifact exceeds its byte bound.", "exhausted", "storage")
        return self.put(relative, source.read_bytes())


def bindings(storage, paths):
    return [{"path": str(path.relative_to(storage.root)), "sha256": digest(path)} for path in paths]


def verify_bindings(root, records, byte_limit):
    require(type(records) is list and records, "The observation lacks artifact bindings.", stage="binding")
    seen, paths, total = set(), [], 0
    for record in records:
        fields(record, {"path", "sha256"}, "artifact binding", "binding")
        require(type(record["path"]) is str, "An artifact path is not a string.", stage="binding")
        relative = Path(record["path"])
        require(relative.parts and not relative.is_absolute() and ".." not in relative.parts
                and record["path"] not in seen, "An artifact path is unsafe or repeated.", stage="binding")
        seen.add(record["path"])
        path = root / relative
        require(path.is_file() and not path.is_symlink()
                and all(not parent.is_symlink() for parent in path.parents if parent != root.parent),
                "An artifact is absent or uses a symbolic link.", stage="binding")
        total += path.stat().st_size
        require(total <= byte_limit, "The retained artifact byte budget is exhausted.", "exhausted", "binding")
        paths.append((path, record["sha256"]))
    for path, expected in paths:
        require(digest(path) == expected, f"An artifact digest differs: {path.relative_to(root)}", stage="binding")


def verify_bundle(previous, limits):
    manifest = load(previous / "bundle.json", min(MAX_JSON, limits["retained_bytes"]))
    fields(manifest, {"schema", "profile", "files"}, "bundle")
    require(type(manifest["schema"]) is int and manifest["schema"] == 1 and manifest["profile"] == PROFILE,
            "The retained bundle uses another profile.", "unsupported")
    require(type(manifest["files"]) is list and len(manifest["files"]) + 1 <= limits["max_files"],
            "The retained file inventory budget is exhausted.", "exhausted")
    verify_bindings(previous, manifest["files"], limits["retained_bytes"] - (previous / "bundle.json").stat().st_size)
    actual = {str(path.relative_to(previous)) for path in previous.rglob("*")
              if path.is_file() and path != previous / "bundle.json"}
    require(actual == {item["path"] for item in manifest["files"]},
            "The retained inventory omits or adds an artifact.", stage="binding")


def retain_sources(storage, previous=None):
    manifest = load(ROOT / "manifest.json")
    fields(manifest, {"schema", "kind", "repository", "revision", "license", "files", "claim"}, "source manifest")
    require(type(manifest["schema"]) is int and manifest["schema"] == 1
            and manifest["kind"] == "compiler-lab-tensor-memory-source-closure", "The source manifest uses another schema.")
    require(type(manifest["files"]) is list and 1 <= len(manifest["files"]) <= 16,
            "The source closure exceeds its admitted file bound.")
    records = [{"path": item["path"], "sha256": item["sha256"]} for item in manifest["files"]]
    verify_bindings(ROOT, records, storage.limits["retained_bytes"])
    paths = [ROOT / name for name in FILES] + [ROOT / record["path"] for record in records]
    retained = []
    for source in paths:
        relative = "inputs/tensor_memory/" + str(source.relative_to(ROOT))
        if previous is not None:
            require(digest(source) == digest(previous / relative), "Use the retained source revision for replay.", stage="binding")
        retained.append(storage.copy(source, relative))
    helper = ROOT.parent / "fursoy_runtime.py"
    if previous is not None:
        require(digest(helper) == digest(previous / "inputs/fursoy_runtime.py"),
                "The process helper revision differs.", stage="binding")
    retained.append(storage.copy(helper, "inputs/fursoy_runtime.py"))
    return manifest, bindings(storage, retained)


def default_request(limits):
    corpus = load(ROOT / "corpus.json")
    return {"schema": 1, "profile": PROFILE, "limits": limits, "cases": copy.deepcopy(corpus["cases"])}


def validate_request(request):
    fields(request, {"schema", "profile", "limits", "cases"}, "request")
    require(type(request["schema"]) is int and request["schema"] == 1, "The request schema must be one.")
    require(request["profile"] == PROFILE, "The request uses another profile.", "unsupported")
    require(type(request["limits"]) is dict and set(request["limits"]) == set(DEFAULT_LIMITS),
            "The request must declare every explicit budget.")
    limits = validate_limits(request["limits"])
    require(type(request["cases"]) is list and 1 <= len(request["cases"]) <= 32,
            "The request needs one through 32 planned cases.")
    seen = set()
    for case in request["cases"]:
        fields(case, CASE_FIELDS, "case")
        name = identifier(case["id"], "case")
        require(name not in seen, "The request repeats a case identity.")
        seen.add(name)
        require(case["expected"] in ("safe", "counterexample"), "The case uses an unknown expected outcome.")
        require(type(case["expected_kinds"]) is list and len(case["expected_kinds"]) <= 16
                and all(type(kind) is str for kind in case["expected_kinds"])
                and len(set(case["expected_kinds"])) == len(case["expected_kinds"]),
                "The expected violation kinds are absent or repeated.")
        require(case["expected"] != "safe" or not case["expected_kinds"],
                "A safe case cannot expect semantic violations.")
    return limits


def identify_python(selected, storage, timeout):
    executable = shutil.which(selected)
    require(executable is not None, f"The selected Python interpreter is absent: {selected}", "unavailable", "tools")
    path = Path(executable).resolve()
    observed = execute([str(path), "-I", "--version"], storage.root, timeout)
    storage.save("python-version.json", observed)
    require(observed["status"] != "timeout", "The Python identity command reached its deadline.", "timeout", "tools")
    require(observed["status"] == "success", "The Python identity command did not complete.", "unavailable", "tools")
    return {"path": str(path), "sha256": digest(path), "version": observed}


def bounded_worker(storage, tool, request_path, result_path, label, limits):
    storage.admit_files(3)
    remaining = storage.remaining([str(result_path.relative_to(storage.root)), label + "-process.json",
                                   label + "-launch-error.json"]) - 32768
    require(remaining >= 4096, "The interpreter output budget is exhausted.", "exhausted", "storage")
    launch_error = storage.root / (label + "-launch-error.json")
    launch_error.parent.mkdir(parents=True, exist_ok=True)
    command = [tool["path"], "-I", "-B", str(storage.root / "inputs/tensor_memory/qualify.py"),
               "--worker", str(request_path), str(result_path), str(remaining)]
    wrapped = [sys.executable, "-I", "-B", "-c", WRAPPER, str(remaining), str(launch_error), *command]
    process = execute(wrapped, storage.root, limits["timeout_seconds"])
    process["subject_arguments"] = command
    code = process["exit_code"]
    process["signal"] = -code if code is not None and code < 0 else None
    if launch_error.is_file():
        process["launcher"] = load(launch_error)
    storage.save(label + "-process.json", process)
    require(process["status"] != "timeout", "The physical interpreter reached its command deadline.", "timeout", "execution")
    require("launcher" not in process and process["status"] != "harness_error",
            "The physical interpreter could not start.", "harness_error", "execution")
    if not result_path.is_file():
        outcome = "exhausted" if process["signal"] == signal.SIGXFSZ else "harness_error"
        raise Problem(outcome, "The physical interpreter did not retain its result.", "execution")
    result = load(result_path, limits["retained_bytes"])
    fields(result, {"schema", "profile", "outcome", "detail", "stage", "runtime", "observations", "budget"},
           "interpreter result", "execution")
    require(type(result["schema"]) is int and result["schema"] == 1 and result["profile"] == PROFILE,
            "The interpreter result uses another profile.", stage="execution")
    if result["outcome"] != "complete":
        require(result["outcome"] in ("invalid", "unsupported", "exhausted", "timeout", "fail", "harness_error"),
                "The interpreter uses an unknown outcome.", stage="execution")
        raise Problem(result["outcome"], result["detail"], result["stage"])
    require(process["status"] == "success" and process["exit_code"] == 0,
            "A producer result cannot override process failure.", "harness_error", "execution")
    require(result["runtime"]["executable_sha256"] == tool["sha256"],
            "The executed interpreter differs from its selected identity.", stage="binding")
    return process, result["observations"]


def qualify_case(storage, case, limits, tool, source_bindings, retained=None):
    prefix = "cases/" + case["id"]
    entry = {"id": case["id"], "outcome": "unverified", "expected": case["expected"],
             "expected_kinds": case["expected_kinds"], "matched": False, "artifacts": {}, "bindings": []}
    budget, started = Budget(limits), time.perf_counter_ns()
    try:
        graph, plan = case["graph"], case["plan"]
        if retained is not None:
            previous, old = retained
            verify_bindings(previous, old["bindings"], limits["retained_bytes"])
            graph = load(previous / old["artifacts"]["graph"])
            plan = load(previous / old["artifacts"]["plan"])
            require(graph == case["graph"] and plan == case["plan"],
                    "The retained graph or plan differs from its request.", stage="binding")
        graph_path = storage.save(prefix + "/graph.json", graph)
        plan_path = storage.save(prefix + "/plan.json", plan)
        analysis = checker.admit(graph, plan, budget)
        analysis_path = storage.save(prefix + "/analysis.json", analysis)
        rows = checker.input_rows(graph, budget)
        references = [{"input": row, "reference": checker.reference(graph, row, budget)} for row in rows]
        inputs_path = storage.save(prefix + "/inputs.json", rows)
        reference_path = storage.save(prefix + "/reference.json", references)
        request = {"schema": 1, "profile": PROFILE, "graph": graph, "plan": plan, "rows": rows, "limits": limits}
        request_path = storage.save(prefix + "/interpreter-request.json", request)
        paths = [graph_path, plan_path, analysis_path, inputs_path, reference_path, request_path]
        entry["bindings"] = bindings(storage, paths)
        entry["artifacts"] = {name: str(path.relative_to(storage.root)) for name, path in
                              (("graph", graph_path), ("plan", plan_path), ("analysis", analysis_path),
                               ("inputs", inputs_path), ("reference", reference_path), ("interpreter_request", request_path))}
        verify_bindings(storage.root, source_bindings + entry["bindings"], limits["retained_bytes"])
        require(digest(Path(tool["path"])) == tool["sha256"], "The Python identity changed before execution.", stage="binding")
        result_path = storage.root / (prefix + "/interpreter-result.json")
        process, traces = bounded_worker(storage, tool, request_path, result_path, prefix + "/interpreter", limits)
        require(type(traces) is list and len(traces) == len(rows), "The execution row population differs.", "fail", "trace")
        validations = [checker.check_trace(graph, plan, row, trace, budget) for row, trace in zip(rows, traces, strict=True)]
        validation_path = storage.save(prefix + "/validation.json", validations)
        trace_path = storage.save(prefix + "/traces.json", traces)
        entry["artifacts"].update(validation=str(validation_path.relative_to(storage.root)),
                                  traces=str(trace_path.relative_to(storage.root)),
                                  interpreter_result=str(result_path.relative_to(storage.root)))
        entry["bindings"].extend(bindings(storage, [validation_path, trace_path, result_path]))
        kinds = sorted({violation["kind"] for result in validations for violation in result["violations"]})
        outcome = "safe" if all(result["outcome"] == "safe" for result in validations) else "counterexample"
        matched = outcome == case["expected"] and set(case["expected_kinds"]) <= set(kinds)
        first = next((violation for result in validations for violation in result["violations"]), None)
        entry.update(outcome=outcome, matched=matched, violation_kinds=kinds, first_counterexample=first,
                     checked_rows=len(rows), checked_steps=sum(result["steps_checked"] for result in validations),
                     graph_sha256=identity(graph), plan_sha256=identity(plan), process=process,
                     detail="Every finite row matches its declared memory-model expectation." if matched
                     else "A finite memory-model result differs from its declared expectation.")
        if retained is not None:
            old_traces = load(retained[0] / retained[1]["artifacts"]["traces"], limits["retained_bytes"])
            old_checks = load(retained[0] / retained[1]["artifacts"]["validation"], limits["retained_bytes"])
            require(traces == old_traces and validations == old_checks,
                    "An identical retained graph and plan changed its byte traces or counterexamples.", "fail", "replay")
    except Problem as error:
        entry.update(outcome=error.outcome, matched=False, stage=error.stage, detail=str(error))
    except (OSError, ValueError, KeyError, TypeError, IndexError, OverflowError) as error:
        entry.update(outcome="invalid", matched=False, stage="admission", detail=str(error))
    entry["budget"], entry["elapsed_ns"] = budget.summary(), time.perf_counter_ns() - started
    storage.save(prefix + "/case-report.json", entry)
    return entry


def substitution_controls(storage, entry, results):
    for name in ("graph", "plan", "traces"):
        original = storage.root / entry["artifacts"][name]
        path = storage.copy(original, "controls/substituted-" + name + ".json")
        storage.put(str(path.relative_to(storage.root)), path.read_bytes() + b"\n")
        try:
            verify_bindings(storage.root, [{"path": str(path.relative_to(storage.root)), "sha256": digest(original)}],
                            storage.limits["retained_bytes"])
        except Problem as error:
            results.append({"name": "substituted-" + name, "outcome": error.outcome, "stage": error.stage,
                            "matched": error.outcome == "invalid" and error.stage == "binding", "detail": str(error)})
        else:
            results.append({"name": "substituted-" + name, "outcome": "pass", "matched": False,
                            "detail": "The binding checker accepted changed artifact bytes."})
        storage.save("controls/results.json", results)


def worker(request_path, result_path, byte_limit):
    budget = None
    result = {"schema": 1, "profile": PROFILE, "outcome": "unverified", "stage": "execution", "detail": None,
              "runtime": {"path": sys.executable, "version": sys.version, "executable_sha256": digest(Path(sys.executable).resolve())},
              "observations": None, "budget": None}
    try:
        integer(byte_limit, "worker output bytes", 4096, 134217728)
        request = load(request_path)
        fields(request, {"schema", "profile", "graph", "plan", "rows", "limits"}, "interpreter request")
        require(type(request["schema"]) is int and request["schema"] == 1 and request["profile"] == PROFILE,
                "The interpreter request uses another profile.", "unsupported")
        budget = Budget(request["limits"])
        require(type(request["rows"]) is list and 1 <= len(request["rows"]) <= budget.limits["max_input_rows"],
                "The interpreter row population exceeds its bound.", "exhausted")
        result["observations"] = []
        for row in request["rows"]:
            result["observations"].append(interpreter.execute(request["graph"], request["plan"], row, budget))
        result.update(outcome="complete", detail="The bounded physical model produced every requested row.")
    except Problem as error:
        result.update(outcome=error.outcome, stage=error.stage, detail=str(error))
    except OSError as error:
        result.update(outcome="exhausted" if error.errno in (errno.ENOSPC, errno.EFBIG) else "harness_error", detail=str(error))
    except (ValueError, KeyError, TypeError, IndexError, OverflowError, RecursionError) as error:
        result.update(outcome="invalid", detail=str(error))
    result["budget"] = budget.summary() if budget else None
    raw = encoded(result)
    if len(raw) > byte_limit:
        result.update(outcome="exhausted", stage="storage", observations=None,
                      detail="The physical result exceeds its retained byte allowance.")
        raw = encoded(result)
    require(len(raw) <= byte_limit, "The interpreter receipt exceeds its byte allowance.", "exhausted", "storage")
    result_path.write_bytes(raw)
    print("Physical model:", result["outcome"])
    return 0 if result["outcome"] == "complete" else 1


def run(arguments):
    out = arguments.out.resolve()
    require(not out.exists(), "The output directory must be new.")
    out.mkdir(parents=True)
    initial_limits = validate_limits({"retained_bytes": arguments.max_storage_mib * MAX_JSON,
                                     "max_steps": arguments.max_steps, "max_input_rows": arguments.max_input_rows,
                                     "timeout_seconds": arguments.timeout_seconds})
    storage = Storage(out, initial_limits)
    report = {"schema": 1, "profile": PROFILE, "outcome": "unverified", "passed": False, "decision": "INCONCLUSIVE",
              "cases": [], "controls": [], "decision_scope": "Conformance to declared finite memory-model expectations, including deliberate unsafe controls.",
              "actual_ggml_execution": {"outcome": "unavailable", "detail": "This profile executes a separate bounded CPU model, not ggml or a device backend."},
              "source_correspondence": {"outcome": "unverified", "detail": "Pinned ggml source supplies concepts, not a source-to-model proof."},
              "trust_boundary": "Independent Python logical and physical models over finite U8 rows and concrete event orders. No universal or kernel proof."}
    started = time.perf_counter_ns()
    try:
        require(os.name == "posix", "The timed physical model profile needs POSIX.", "unsupported")
        previous = arguments.replay.resolve() if arguments.replay else None
        source = previous / "request.json" if previous else arguments.request
        request = load(source) if source else default_request(initial_limits)
        limits = validate_request(request)
        report["requested_cases"] = len(request["cases"])
        report["requested_case_ids"] = [case["id"] for case in request["cases"]]
        input_size = source.stat().st_size if source else len(encoded(request))
        require(input_size <= limits["input_bytes"], "The request input byte budget is exhausted.", "exhausted")
        limits["retained_bytes"] = min(initial_limits["retained_bytes"], limits["retained_bytes"])
        storage = Storage(out, limits)
        if source:
            retained_request = storage.copy(source, "request.json")
            require(load(retained_request, limits["input_bytes"]) == request, "The input request changed before its snapshot.", stage="binding")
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
        manifest, source_bindings = retain_sources(storage, previous)
        report["source"], report["source_bindings"] = manifest, source_bindings
        tool = identify_python(arguments.python, storage, limits["timeout_seconds"])
        if old:
            require(tool["sha256"] == old["python"]["sha256"], "The Python identity differs from the retained execution.", "unsupported", "tools")
        report["python"] = tool
        old_cases = {case["id"]: case for case in old["cases"]} if old else {}
        if old:
            require(set(old_cases) == {case["id"] for case in request["cases"]}, "The retained case population differs.", stage="binding")
        for case in request["cases"]:
            retained = (previous, old_cases[case["id"]]) if previous else None
            report["cases"].append(qualify_case(storage, case, limits, tool, source_bindings, retained))
        matched = [case for case in report["cases"] if case["matched"]]
        if matched:
            substitution_controls(storage, matched[0], report["controls"])
        failed = next((case for case in report["cases"] if not case["matched"]), None)
        control = next((item for item in report["controls"] if not item["matched"]), None)
        if failed or control:
            cause = failed or control
            outcome = "fail" if cause["outcome"] in ("safe", "counterexample", "pass") else cause["outcome"]
            report.update(outcome=outcome, detail=cause["detail"], decision="NO-GO" if outcome == "fail" else "INCONCLUSIVE")
        else:
            report.update(outcome="pass", passed=True, decision="GO",
                          detail="Every requested finite memory-model expectation and binding control matches.")
    except Problem as error:
        report.update(outcome=error.outcome, detail=str(error), stage=error.stage,
                      decision="NO-GO" if error.outcome == "fail" else "INCONCLUSIVE")
    except RecursionError:
        report.update(outcome="exhausted", detail="The JSON depth exceeds the bounded parser profile.")
    except (OSError, ValueError, KeyError, TypeError, IndexError, OverflowError) as error:
        report.update(outcome="invalid", detail=str(error))
    report["elapsed_ns"] = time.perf_counter_ns() - started
    report.setdefault("requested_cases", len(report.get("request", {}).get("cases", [])))
    report["matched_cases"] = sum(case["matched"] for case in report["cases"])
    report["incomplete_cases"] = report["requested_cases"] - sum(case["outcome"] in ("safe", "counterexample") for case in report["cases"])
    raw = encoded(report)
    if len(raw) > storage.reserve // 2:
        report = {"schema": 1, "profile": PROFILE, "outcome": "exhausted", "passed": False, "decision": "INCONCLUSIVE",
                  "detail": "The report byte budget is exhausted. Named case artifacts retain partial observations.",
                  "requested_cases": report["requested_cases"], "requested_case_ids": report.get("requested_case_ids", []),
                  "matched_cases": report["matched_cases"], "incomplete_cases": report["incomplete_cases"]}
        raw = encoded(report)
    (out / "report.json").write_bytes(raw)
    inventory = [{"path": str(path.relative_to(out)), "sha256": digest(path)} for path in sorted(out.rglob("*"))
                 if path.is_file() and path != out / "bundle.json"]
    (out / "bundle.json").write_bytes(encoded({"schema": 1, "profile": PROFILE, "files": inventory}))
    for case in report.get("cases", []):
        print(case["id"] + ": " + case["outcome"] + " (expected " + case["expected"] + ")")
    print("Tensor memory qualification:", report["outcome"])
    print("Finite profile decision:", report["decision"])
    print("Report:", out / "report.json")
    return 0 if report["passed"] else 1


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "--worker":
        return worker(Path(sys.argv[2]), Path(sys.argv[3]), int(sys.argv[4]))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--request", type=Path)
    selection.add_argument("--replay", type=Path)
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--max-storage-mib", type=int, default=16)
    parser.add_argument("--max-steps", type=int, default=DEFAULT_LIMITS["max_steps"])
    parser.add_argument("--max-input-rows", type=int, default=DEFAULT_LIMITS["max_input_rows"])
    parser.add_argument("--timeout-seconds", type=int, default=30)
    arguments = parser.parse_args()
    try:
        return run(arguments)
    except Problem as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())

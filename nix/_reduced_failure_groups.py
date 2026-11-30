"""Private reader for the advisory reduced-failure index.

The index reads evidence. It does not run compilers or authenticate receipt
producers. Paths in the manifest are relative to the manifest directory.
"""

from collections import defaultdict
from hashlib import sha256
import json
from pathlib import Path
import re

from campaign_report import UNRESOLVED, parse_campaign_report


MAX_WORD = (1 << 64) - 1
OPS_1 = frozenset("add sub mul xor and or shl shr signed_shr rotate_left".split())
OPS_2 = OPS_1 | frozenset(
    "unsigned_div signed_div unsigned_rem signed_rem unsigned_min unsigned_max "
    "signed_min signed_max leading_zeros trailing_zeros pop_count byte_swap".split())
PREDICATE = ("backend", "phase", "outcome", "exit_code", "diagnostic", "references")


class EvidenceError(ValueError):
    """A record does not supply the required evidence."""


def require(condition, reason):
    if not condition:
        raise EvidenceError(reason)


def check_object(value, reason):
    require(isinstance(value, dict), reason)
    return value


def array(value, reason):
    require(isinstance(value, list), reason)
    return value


def integer(value, maximum=MAX_WORD):
    return type(value) is int and 0 <= value <= maximum


def text(value):
    return isinstance(value, str) and bool(value.strip())


def schema(value):
    return isinstance(value, dict) and integer(value.get("schema"), 1) and value["schema"] == 1


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True, allow_nan=False)


def equal(lhs, rhs):
    # Python otherwise considers True, 1 and 1.0 equal.
    return canonical(lhs) == canonical(rhs)


def digest(data):
    return sha256(data).hexdigest()


def file_ref(path, data):
    return {"path": str(path), "sha256": digest(data)}


def unique_object(pairs):
    value = dict(pairs)
    require(len(value) == len(pairs), "duplicate JSON key")
    return value


def load(path):
    data = path.read_bytes()
    value = json.loads(data, object_pairs_hook=unique_object)
    canonical(value)  # Reject non-finite numbers, including overflow in JSON floats.
    return value, file_ref(path, data)


def words(value, count=None):
    return (isinstance(value, list) and bool(value) and all(integer(word) for word in value)
            and (count is None or len(value) == count))


def case_shape(case):
    """Describe generated Case schemas 1 and 2, not arbitrary source text."""
    require(isinstance(case, dict) and case.keys() <= {"schema", "seed", "steps", "inputs", "buffers"},
            "unsupported case fields or contract")
    version = case.get("schema")
    require(type(version) is int and version in (1, 2) and integer(case.get("seed")), "unsupported case schema")
    inputs = case.get("inputs")
    steps = case.get("steps")
    require(isinstance(inputs, list) and 1 <= len(inputs) <= 128 and all(words(row, 2) for row in inputs)
            and isinstance(steps, list) and len(steps) <= 256, "invalid case inputs or steps")
    buffers = case.get("buffers")
    if buffers is not None:
        require(isinstance(buffers, dict) and buffers.keys() == {"input", "output_len"}
                and isinstance(buffers["input"], list) and len(buffers["input"]) <= 16
                and all(integer(word) for word in buffers["input"])
                and integer(buffers["output_len"], 16), "unsupported buffers")
    slots = {}
    ops = OPS_1 if version == 1 else OPS_2

    def op(value):
        return isinstance(value, str) and value in ops

    def slot(value):
        require(integer(value, 3), "invalid save slot")
        return slots.setdefault(value, len(slots))

    fields = {
        "scalar": {"op", "immediate"}, "loop": {"op", "immediate", "limit"},
        "branch": {"condition", "pivot", "then_op", "else_op", "immediate"},
        "switch": {"cases", "default"}, "load": {"index"}, "store": {"index"},
        "save": {"slot"}, "narrow": {"op", "immediate", "bits", "signed"},
    }
    normalized = []
    for original in steps:
        step = dict(check_object(original, "invalid step"))
        kind = step.pop("kind", None)
        require(isinstance(kind, str) and kind in fields, "unsupported step kind")
        defaults = {"operand": "mixed"} if kind in ("scalar", "loop", "branch", "narrow") else {}
        if kind == "scalar":
            defaults["wide"] = False
        if kind == "branch":
            defaults.update(mask=MAX_WORD, select=False)
        require(fields[kind] <= step.keys() <= fields[kind] | defaults.keys(), "unsupported step fields")
        step = defaults | step
        for key in step.keys() & {"op", "then_op", "else_op"}:
            require(op(step[key]), "unsupported operation")
        for key in step.keys() & {"immediate", "pivot", "mask"}:
            require(integer(step[key]), "invalid immediate, pivot or mask")
        for key in step.keys() & {"wide", "select", "signed"}:
            require(type(step[key]) is bool, "invalid step flag")
        if version == 1:
            require(kind not in ("save", "narrow") and equal({key: step[key] for key in defaults}, defaults),
                    "step requires case schema 2")
        if "operand" in step:
            operand = step["operand"]
            if isinstance(operand, dict) and operand.keys() == {"saved"}:
                step["operand"] = {"saved": slot(operand["saved"])}
            else:
                require(operand in ("mixed", "constant", "input", "first"), "unsupported operand")
        if kind == "save":
            step["slot"] = slot(step["slot"])
        elif kind in ("load", "store"):
            size = 0 if buffers is None else (len(buffers["input"]) if kind == "load" else buffers["output_len"])
            require(integer(step["index"], size - 1), "invalid memory index")
        elif kind == "narrow":
            require(integer(step["bits"]) and step["bits"] in (8, 16, 32), "unsupported operation width")
        elif kind == "loop":
            require(integer(step["limit"], 32), "invalid loop limit")
        elif kind == "branch":
            require(step["condition"] in ("equal", "unsigned_less", "signed_less")
                    and (step["condition"] == "equal" or step["mask"] == MAX_WORD), "invalid branch condition")
        elif kind == "switch":
            arms, default = step["cases"], step["default"]
            require(isinstance(arms, list) and len(arms) <= 32 and all(
                isinstance(arm, list) and len(arm) == 3 and integer(arm[0]) and op(arm[1]) and integer(arm[2])
                for arm in arms), "invalid switch arms")
            require(len({arm[0] for arm in arms}) == len(arms) and isinstance(default, list)
                    and len(default) == 2 and op(default[0]) and integer(default[1]), "invalid switch edges")
        normalized.append({"kind": kind, **step})
    return {"schema": 1, "format": "compiler-lab/generated-case", "case_schema": version,
            "word_bits": 64, "steps": normalized, "input_rows": len(inputs),
            "buffers": None if buffers is None else {"input_words": len(buffers["input"]),
                                                     "output_words": buffers["output_len"]}}


def observation_key(observation):
    return tuple(observation.get(key) for key in PREDICATE[:3])


def process(observation):
    run = observation.get("rust_run") or {}
    return observation.get("process") or run.get("build" if observation.get("phase") == "build" else "execution") or {}


def checked_output(observation, expected, outcome):
    values = observation.get("values")
    status = process(observation)
    if (observation.get("outcome") != outcome or not words(values, len(expected))
            or status.get("status") != "success" or not integer(status.get("exit_code"), 0)):
        return False
    backend = observation.get("backend")
    if not text(backend):
        return False
    if backend.startswith(("c-", "cpp-")):
        compile_process = observation.get("compile_process") or {}
        if compile_process.get("status") != "success" or not integer(compile_process.get("exit_code"), 0):
            return False
    if backend.startswith("rustc-") and (observation.get("rust_run") or {}).get("backend_verified") is not True:
        return False
    return (values == expected) == (outcome == "pass")


def matches_failure(observation, expected, predicate):
    if observation_key(observation) != observation_key(predicate):
        return False
    if not equal(process(observation).get("exit_code"), predicate["exit_code"]):
        return False
    if predicate["outcome"] == "mismatch":
        return predicate["diagnostic"] is None and checked_output(observation, expected, "mismatch")
    # Retain the reducer's exact diagnostic except for numeric panic thread IDs.
    status = process(observation)
    diagnostic = re.sub(r"(?m)^(thread '[^\n]*?') \([0-9]+\)( panicked at)", r"\1\2",
                        str(status.get("stderr", "")).strip())
    return (predicate["outcome"] in ("execution_failure", "compiler_failure")
            and status.get("status") == "failure" and type(status.get("exit_code")) is int
            and text(diagnostic) and diagnostic == predicate["diagnostic"])


def report_matches_copy(saved, case_report):
    return schema(saved) and all(key in saved and equal(saved[key], case_report.get(key))
                                 for key in ("seed", "expected", "observations")) and equal(
        saved.get("compilations", {}), case_report.get("compilations", {}))


def reproduction(directory, case, observation, member):
    record, ref = load(directory / "reduction.json")
    member["reduction"] = ref
    require(schema(record) and record.get("success") is True and record.get("outcome") == "pass",
            "reduction did not record successful reproduction")
    original, member["original_report"] = load(directory / "original" / "report.json")
    require(report_matches_copy(original, case.raw), "original report does not match campaign case")
    predicate = check_object(record.get("failure"), "missing failure predicate")
    require(predicate.keys() == set(PREDICATE) and matches_failure(observation, list(case.expected), predicate),
            "reduction predicate does not match selected campaign observation")
    references = array(predicate["references"], "invalid predicate references")
    require(references and all(text(item) for item in references) and len(set(references)) == len(references)
            and predicate["backend"] not in references, "invalid predicate references")
    evaluation = record.get("final_evaluation")
    attempts = array(record.get("attempts"), "missing reduction attempts")
    require(integer(evaluation) and evaluation > 0 and equal(evaluation, record.get("evaluations")),
            "missing final evaluation")
    indices = [i for i, item in enumerate(attempts) if isinstance(item, dict) and equal(item.get("evaluation"), evaluation)]
    require(indices == [len(attempts) - 1], "final evaluation is absent, ambiguous or not last")
    index = indices[0]
    attempt = attempts[index]
    member["final_attempt_pointer"] = f"/attempts/{index}"
    require(attempt.get("accepted") is True and attempt.get("error") is None, "final evaluation was rejected")
    reduced, member["reduced_case"] = load(directory / "case.json")
    report = check_object(attempt.get("report"), "missing final reproduction report")
    saved, member["reduced_report"] = load(directory / "report.json")
    require(isinstance(reduced, dict) and equal(reduced, attempt.get("case")) and schema(report)
            and equal(reduced.get("seed"), case.seed) and equal(report.get("seed"), case.seed)
            and report_matches_copy(saved, report), "final report does not bind the reduced case")
    expected = report.get("expected")
    trials = array(report.get("observations"), "missing final observations")
    require(words(expected) and all(isinstance(trial, dict) for trial in trials), "invalid final observations")
    targets = [i for i, trial in enumerate(trials) if matches_failure(trial, expected, predicate)]
    require(len(targets) == 1, "final evaluation did not reproduce the selected predicate exactly once")
    for backend in references:
        qualifying = [trial for trial in trials if trial.get("backend") == backend]
        require(len(qualifying) == 1 and checked_output(qualifying[0], expected, "pass"),
                "final evaluation lacks a passing predicate reference")
    target = targets[0]
    member.update(predicate=predicate, final_observation_index=target, expected=expected,
                  observed=trials[target].get("values"))
    return record, reduced, report, target


def reduced_source(directory, record, member):
    backend = member["predicate"]["backend"]
    compiler = None
    if backend.startswith(("c-", "cpp-")):
        path = directory / "export" / ("case.cpp" if backend.startswith("cpp-") else "case.c")
        receipt, member["standalone_reproduction"] = load(directory / "export" / "reproduction.json")
        summary = check_object(record.get("reproduction"), "missing reproduction summary")
        require(schema(receipt) and all(item.get("verified") is True and item.get("status") == "verified"
                                        for item in (receipt, summary))
                and summary.get("directory") == "export" and receipt.get("source") == summary.get("source") == path.name
                and observation_key(receipt) == observation_key(member["predicate"])
                and equal(receipt.get("expected"), member["expected"])
                and equal(receipt.get("observed"), member["observed"]), "standalone reproduction is not verified for this witness")
        data = path.read_bytes()
        # The existing summary calls its BLAKE3 field source_sha256. Do not
        # reinterpret it as SHA-256. Check the two producer copies byte for byte.
        require(bool(data) and data == (directory / path.name).read_bytes(), "standalone source differs from reduced source")
        compiler = check_object(receipt.get("compiler"), "missing standalone compiler identity")
    else:
        source = next((name for prefix, name in (("clif-", "case.json"), ("rustc-", "case.rs"),
                                                 ("wasm-", "case.wasm"), ("verilog-", "candidate.v"))
                       if backend.startswith(prefix)), None)
        require(source is not None, "unsupported reduced source format")
        path = directory / source
        data = path.read_bytes()
        require(bool(data), "empty reduced source")
    member["source"] = file_ref(path, data)
    return compiler


def build_identity(value):
    compiler = check_object(value, "missing compiler identity")
    build = compiler.get("build")
    require(compiler.keys() == {"family", "version", "build"} and text(compiler["family"])
            and text(compiler["version"]) and isinstance(build, str)
            and re.fullmatch(r"(?:blake3|sha256):[0-9a-f]{64}", build), "invalid compiler identity")
    return compiler


def native_trials(report, target):
    observations = report["observations"]
    compilations = check_object(report.get("compilations", {}), "invalid compilation records")
    if not observations[target]["backend"].startswith("clif-checked-"):
        return []
    trials, identities = [], set()
    for index, observation in enumerate(observations):
        backend = observation.get("backend")
        if not text(backend) or not backend.startswith("clif-checked-") or backend not in compilations:
            continue
        record = compilations[backend]
        require(schema(record) and record.get("subject_kind") == "case" and record.get("profile") == "checked"
                and isinstance(record.get("case_blake3"), str)
                and re.fullmatch(r"[0-9a-f]{64}", record["case_blake3"]), "invalid checked compilation evidence")
        identities.add(record["case_blake3"])
        mode = backend.removeprefix("clif-checked-")
        version = record.get("compiler")
        require(text(version) and record.get("optimization") == mode, "invalid checked compiler identity or mode")
        trials.append({"mode": mode, "observation": index, "target": record.get("target"), "backend": "clif-checked",
                       "compiler": {"family": "cranelift-codegen", "version": version,
                                    "build": f"blake3:{record.get('compiler_binary_blake3')}"},
                       "effective": record.get("effective")})
    require(len(identities) <= 1, "checked trials have different case identities")
    return trials


def mode_receipt(path, modes, report, target, member, standalone):
    def backend_family(name):
        if not text(name):
            return None
        # These producers encode their same-compiler mode in the last suffix.
        return re.sub(r"-(?:[oO][0-9]+|none|speed(?:_and_size)?)$", "", name)

    if path is None:
        trials = native_trials(report, target)
        require(trials, "no measured mode receipt")
        member["mode_receipt"] = member["reduction"]
    else:
        data, member["mode_receipt"] = load(path)
        require(schema(data), "unsupported mode receipt schema")
        require(data.get("input_sha256") == member["source"]["sha256"]
                and data.get("reduction_sha256") == member["reduction"]["sha256"],
                "mode receipt does not bind the reduced source and evaluation")
        trials = array(data.get("trials"), "missing mode trials")
    predicate, expected = member["predicate"], member["expected"]
    observations = report["observations"]
    member["mode_trials"] = accepted = []
    seen_modes, seen_indices = set(), set()
    for item in trials:
        item = check_object(item, "invalid mode trial")
        require(item.keys() == {"mode", "observation", "compiler", "target", "backend", "effective"},
                "invalid mode trial fields")
        mode, index = item["mode"], item["observation"]
        require(text(mode) and mode not in seen_modes and integer(index, len(observations) - 1)
                and index not in seen_indices, "missing, duplicated or ambiguous mode observation")
        compiler = build_identity(item["compiler"])
        require(text(item["target"]) and text(item["backend"]) and isinstance(item["effective"], dict)
                and item["effective"].get("optimization") == mode, "missing effective mode configuration")
        observation = observations[index]
        observed_backend = observation.get("backend")
        family = backend_family(observed_backend)
        require(family == backend_family(observations[target].get("backend")),
                "mode trial uses a different observed backend family or profile")
        if family in ("clif", "clif-checked"):
            require(observed_backend == f"{family}-{mode}", "mode trial conflicts with the native backend mode")
        if index == target and standalone is not None:
            require(compiler["build"] == f"blake3:{standalone.get('blake3')}",
                    "selected mode build differs from the standalone reproduction")
        # Use the selected backend's phase and failure kind. A different mode
        # can have a distinct producer backend name, but not a different predicate.
        mode_predicate = dict(predicate, backend=observation.get("backend"))
        if (observation.get("phase") == predicate["phase"]
                and checked_output(observation, expected, "pass")):
            outcome = "pass"
        elif matches_failure(observation, expected, mode_predicate):
            outcome = "reproduced"
        else:
            outcome = "unknown"
        accepted.append({**item, "observed_backend": observation.get("backend"), "outcome": outcome,
                         "observed": observation.get("values")})
        seen_modes.add(mode)
        seen_indices.add(index)
    accepted.sort(key=lambda trial: trial["mode"])
    selected = next((trial for trial in accepted if trial["observation"] == target), None)
    require(selected is not None and selected["outcome"] == "reproduced", "missing measured mode for selected reproduction")
    for trial in accepted:
        require(all(equal(trial[key], selected[key]) for key in ("compiler", "target", "backend")),
                "mode trials use different compiler builds, targets or backends")
        native = report.get("compilations", {}).get(trial["observed_backend"])
        if native is not None:
            require(isinstance(native, dict) and native.get("target") == trial["target"]
                    and f"blake3:{native.get('compiler_binary_blake3')}" == trial["compiler"]["build"]
                    and equal(native.get("effective"), trial["effective"]), "mode trial conflicts with native compilation evidence")
            trial["target_configuration"] = {key: native.get(key) for key in ("isa_flags", "flags")}
        if trial["observed_backend"].startswith("clif-checked-"):
            require(native is not None, "checked trial lacks native compilation evidence")
            if trial["outcome"] == "pass" or (predicate["outcome"] == "mismatch" and trial["outcome"] == "reproduced"):
                require(all(native.get(key) == "pass" for key in ("compilation", "ir_verification", "allocation_checking")),
                        "checked trial did not pass its compilation checks")
    require(set(modes) <= seen_modes and all(trial["outcome"] != "unknown" for trial in accepted),
            "mode profile is incomplete or has an unknown result")
    profile = [{key: trial[key] for key in ("mode", "target", "backend", "observed_backend", "effective",
                                          "outcome", "target_configuration") if key in trial}
               | {"compiler_family": trial["compiler"]["family"]} for trial in accepted]
    return profile, selected


def pass_receipts(path, member, selected):
    data, member["pass_receipt"] = load(path)
    require(schema(data), "unsupported pass receipt schema")
    receipts = array(data.get("receipts"), "missing pass receipts")
    accepted = []
    # r[impl reduced_groups.pass]
    for index, receipt in enumerate(receipts):
        try:
            receipt = check_object(receipt, "invalid pass receipt")
            binding = {"input_sha256": member["source"]["sha256"],
                       "reduction_sha256": member["reduction"]["sha256"],
                       "mode_receipt_sha256": member["mode_receipt"]["sha256"],
                       "trial": selected["observation"], "compiler": selected["compiler"],
                       "predicate": member["predicate"]}
            require(all(key in receipt and equal(receipt[key], value) for key, value in binding.items()),
                    "pass receipt does not match the input, build, trial or predicate")
            pipeline = array(receipt.get("pipeline"), "missing ordered pipeline")
            cut = receipt.get("occurrence")  # zero-based index in the full pipeline
            require(all(text(name) for name in pipeline) and integer(cut, len(pipeline) - 1)
                    and receipt.get("pass") == pipeline[cut], "pass name does not match its pipeline occurrence")
            require(member["predicate"]["outcome"] == "mismatch", "unsupported pass predicate")
            before = {"cut": cut, "outcome": "pass", "values": member["expected"]}
            after = {"cut": cut + 1, "outcome": "mismatch", "values": member["observed"]}
            require(equal(before, receipt.get("before")) and equal(after, receipt.get("after")),
                    "missing adjacent measured transition for the reduced wrong result")
            descriptor = {"schema": 1, "pipeline": pipeline, "occurrence": cut, "pass": pipeline[cut],
                          "transition": ["pass", "mismatch"], "mode": selected["mode"]}
            accepted.append((descriptor, f"/receipts/{index}"))
        except EvidenceError as error:
            member.setdefault("rejected_pass_receipts", []).append({"pointer": f"/receipts/{index}", "reason": str(error)})
    return accepted


def escape_pointer(key):
    return key.replace("~", "~0").replace("/", "~1")


def signature_refs(report, case, observation):
    # Campaign schema 1 lists bundle names, not observation positions. Keep
    # those references separate from signature entries with a matching selector.
    bundle = f"case-{case.index:06}-seed-{case.seed}"
    result = {}
    for name in ("failure_groups", "failure_subgroups"):
        result[name] = [f"/{name}/{escape_pointer(key)}/{index}"
                        for key, members in sorted(report.raw.get(name, {}).items())
                        for index, item in enumerate(members) if item == bundle]
    known = {key for key, members in report.raw.get("failure_subgroups", {}).items() if bundle in members}
    result["signature_candidates"] = [f"/failure_signatures/{escape_pointer(key)}" for key, entry in
                                      sorted(report.raw.get("failure_signatures", {}).items())
                                      if key in known and observation_key(entry) == observation_key(observation)]
    return result


def exact_mismatch_refs(directory, report, case, observation, member):
    if observation.outcome != "mismatch" or not observation.values:
        return
    try:
        original, member["original_case"] = load(directory / "original" / "case.json")
        shape = case_shape(original)
    except (OSError, ValueError, RecursionError):
        return  # Keep the source report links when exact witness matching is unavailable.
    if original["seed"] != case.seed:
        return
    expected, actual = list(case.expected), list(observation.values)
    mismatch = [i for i, (a, b) in enumerate(zip(expected, actual)) if a != b]
    mismatch.extend(range(min(len(expected), len(actual)), max(len(expected), len(actual))))
    if not mismatch:
        return
    stride = 1 + (shape["buffers"] or {}).get("output_words", 0)
    row = mismatch[0] // stride
    if row >= len(original["inputs"]):
        return
    start, end = row * stride, (row + 1) * stride
    witness = {"first_mismatch_word": mismatch[0], "input_index": row, "input": original["inputs"][row],
               "output_stride": stride, "expected_window": expected[start:end], "actual_window": actual[start:end],
               "mismatched_words": mismatch, "expected_len": len(expected), "actual_len": len(actual)}
    current = process(observation.raw)
    build = (observation.raw.get("rust_run") or {}).get("build") or {}
    process_identity = {"status": current.get("status"), "exit_code": current.get("exit_code"),
                        "build_status": build.get("status"), "build_exit_code": build.get("exit_code")}
    refs = member["signature_references"]
    refs["matched_signatures"] = [pointer for key, entry in sorted(report.raw.get("failure_signatures", {}).items())
                                  if (pointer := f"/failure_signatures/{escape_pointer(key)}") in refs["signature_candidates"]
                                  and schema(entry) and entry.get("diagnostic") is None
                                  and equal(entry.get("witness"), witness) and equal(entry.get("process"), process_identity)]


def counts(members):
    cases = {(member["run"], member["case_index"]) for member in members}
    return {"members": len(members), "cases": len(cases), "campaigns": len({run for run, _ in cases})}


def index(manifest_path, *, shape_lookup=digest):
    """Build a deterministic index. The shape hash selects a bucket only."""
    manifest_path = Path(manifest_path)
    manifest, _ = load(manifest_path)
    require(schema(manifest), "unsupported manifest schema")
    modes = array(manifest.get("modes", ["none", "speed"]), "modes must be an array")
    require(modes and all(text(mode) for mode in modes) and len(set(modes)) == len(modes), "invalid required modes")
    runs = array(manifest.get("runs"), "runs must be an array")
    require(runs and all(isinstance(run, dict) and text(run.get("run")) and text(run.get("report")) for run in runs),
            "each run needs a key and final report path")
    require(len({run["run"] for run in runs}) == len(runs), "duplicate run key")
    root = manifest_path.parent
    buckets, insufficient, unclassified = defaultdict(dict), [], []
    seen_reports = set()
    for run in sorted(runs, key=lambda item: item["run"]):
        path = root / run["report"]
        require(path.name == "campaign.json" and path.resolve() not in seen_reports,
                "each run needs a distinct final campaign.json path")
        seen_reports.add(path.resolve())
        report_bytes = path.read_bytes()
        report = parse_campaign_report(report_bytes)
        report_ref = file_ref(path, report_bytes)
        mapping = {}
        for item in array(run.get("reductions", []), "reductions must be an array"):
            item = check_object(item, "invalid reduction mapping")
            ci, oi = item.get("case"), item.get("observation")
            require(integer(ci, len(report.cases) - 1) and integer(oi, len(report.cases[ci].observations) - 1)
                    and text(item.get("directory")) and (ci, oi) not in mapping
                    and all(key not in item or text(item[key]) for key in ("modes", "passes")),
                    "invalid or duplicated reduction mapping")
            require(report.cases[ci].observations[oi].outcome not in UNRESOLVED | {"pass"},
                    "reduction mapping must select a failed observation")
            mapping[ci, oi] = item
        for case in report.cases:
            for oi, observation in enumerate(case.observations):
                if observation.outcome in UNRESOLVED | {"pass"}:
                    continue
                pointer = f"/results/{case.index}/observations/{oi}"
                member = {"run": run["run"], "report": report_ref, "case_index": case.index, "seed": case.seed,
                          "observation_index": oi, "observation_pointer": pointer,
                          "observation": {key: observation.raw.get(key) for key in ("backend", "phase", "outcome")},
                          "signature_references": signature_refs(report, case, observation.raw)}
                item = mapping.get((case.index, oi))
                if item is None:
                    insufficient.append({**member, "reason": "no reduction for this observation"})
                    continue
                directory = root / item["directory"]
                member["reduction_directory"] = str(directory)
                # r[impl reduced_groups.shape]
                try:
                    record, reduced, final_report, target = reproduction(directory, case, observation.raw, member)
                    exact_mismatch_refs(directory, report, case, observation, member)
                except (OSError, ValueError, AttributeError, RecursionError) as error:
                    insufficient.append({**member, "reason": str(error)})
                    continue
                try:
                    require(not record.get("rtl") or (isinstance(record["rtl"], dict)
                            and record["rtl"].get("witness_mode") == "generated-candidate"),
                            "retained RTL is not a generated Case shape")
                    shape = case_shape(reduced)
                except EvidenceError as error:
                    unclassified.append({**member, "reason": str(error)})
                    continue
                try:
                    stride = 1 + (shape["buffers"] or {}).get("output_words", 0)
                    require(len(member["expected"]) == shape["input_rows"] * stride,
                            "final output width does not match the reduced case")
                    standalone = reduced_source(directory, record, member)
                except (OSError, ValueError, RecursionError) as error:
                    insufficient.append({**member, "reason": str(error)})
                    continue
                key = shape_lookup(canonical(shape).encode("ascii"))
                member["shape_key"] = key
                # r[impl reduced_groups.modes]
                try:
                    mode_path = root / item["modes"] if "modes" in item else None
                    profile, selected = mode_receipt(mode_path, modes, final_report, target, member, standalone)
                except (OSError, ValueError, AttributeError, RecursionError) as error:
                    insufficient.append({**member, "shape": shape, "mode_comparison": "unknown", "reason": str(error)})
                    continue
                passes = []
                member["pass_status"] = "unknown"
                if "passes" in item:
                    try:
                        passes = pass_receipts(root / item["passes"], member, selected)
                    except (OSError, ValueError, RecursionError) as error:
                        member["pass_reason"] = str(error)
                if passes:
                    member["pass_status"] = "witnessed"
                predicate = dict(member["predicate"], references=sorted(member["predicate"]["references"]))
                descriptor = {"schema": 1, "shape": shape, "predicate": predicate, "profile": profile,
                              "selected_mode": selected["mode"]}
                bucket = buckets[key]
                group = bucket.setdefault(canonical(descriptor), {"descriptor": descriptor, "shape_key": key,
                                                                  "members": [], "pass_subgroups": {}})
                group["members"].append(member)
                for pass_descriptor, receipt_pointer in passes:
                    subgroup = group["pass_subgroups"].setdefault(canonical(pass_descriptor),
                        {"descriptor": pass_descriptor, "members": {}})
                    ref = subgroup["members"].setdefault((member["run"], case.index, oi),
                        {"run": member["run"], "case_index": case.index, "observation_index": oi,
                         "receipt": member["pass_receipt"], "receipt_pointers": []})
                    ref["receipt_pointers"].append(receipt_pointer)
    # r[impl reduced_groups.advisory]
    groups = []
    for _, bucket in sorted(buckets.items()):
        for _, group in sorted(bucket.items()):
            groups.append({**group, "counts": counts(group["members"]), "pass_subgroups": [
                {"descriptor": subgroup["descriptor"], "members": list(subgroup["members"].values()),
                 "counts": counts(subgroup["members"].values())}
                for _, subgroup in sorted(group["pass_subgroups"].items())]})
    return {"schema": 1, "advisory": True, "required_modes": sorted(modes), "groups": groups,
            "insufficient_evidence": insufficient, "unclassified": unclassified}

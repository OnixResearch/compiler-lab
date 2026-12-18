"""Version 1 evaluator-only lock and selection seal."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat

MIB = 1024 * 1024
POSITIONS = ("first", "final")
PARTITION_FIELDS = ("schema", "semantic_identity", "feedback_identity", "scored_identity",
                    "attempt_budget", "feedback_budget", "feedback_policy", "selection")
TOOL_NAMES = {"compiler_lab", "assembler", "objdump", "clang", "isolation"}
HOSTS = {"darwin": ("macos", "aarch64-apple-darwin", "apple_aarch64"),
         "linux": ("linux", "aarch64-unknown-linux-gnu", "system_v")}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def compact(value, *, sort=False):
    return json.dumps(value, sort_keys=sort, ensure_ascii=False, allow_nan=False,
                      separators=(",", ":")).encode()


def identity(value):
    return sha(compact(value, sort=True))


def digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def text(value):
    return isinstance(value, str) and bool(value.strip())


def label(value):
    return isinstance(value, str) and re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", value) is not None


def fields(value, names, reason):
    require(isinstance(value, dict) and value.keys() == set(names.split()), reason)


def json_value(data):
    def pairs(items):
        obj = dict(items)
        require(len(obj) == len(items), "Duplicate JSON field")
        return obj

    def invalid_constant(_):
        raise ValueError("Invalid JSON number")

    return json.loads(data, object_pairs_hook=pairs, parse_constant=invalid_constant)


def read(path, limit=32 * MIB):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_size <= limit, "Invalid evidence file")
        data = stream.read(limit + 1)
        require(len(data) <= limit, "Evidence file exceeds limit")
        return data


def pinned(path, expected):
    data = read(path)
    require(digest(expected) and sha(data) == expected, "Owner digest differs")
    return json_value(data)


class Objects:
    """Content store in evaluator custody. Nothing resolves a path from a report."""
    def __init__(self, path):
        self.path = Path(path).resolve(strict=True)

    def get(self, expected, limit=32 * MIB):
        require(digest(expected), "Invalid object digest")
        data = read(self.path / expected, limit)
        require(sha(data) == expected, "Object digest differs")
        return data

    def json(self, expected):
        return json_value(self.get(expected))


def structural(case):
    kinds, operations = set(), set()
    for step in case["steps"]:
        kinds.add(step["kind"])
        for name in ("op", "then_op", "else_op", "condition"):
            if name in step:
                operations.add(f"{name}:{compact(step[name]).decode()}")
        if step["kind"] == "switch":
            operations.update(f"switch_arm_op:{compact(op).decode()}" for _, op, _ in step["cases"])
            operations.add(f"switch_default_op:{compact(step['default'][0]).decode()}")
    group = {"kinds": sorted(kinds), "operations": sorted(operations)}
    if case.get("buffers") is not None:
        group["buffered"] = True
    return identity(group)


def inputs(case):
    values = case.get("inputs") if isinstance(case, dict) else None
    require(isinstance(values, list) and 1 <= len(values) <= 128 and all(
        isinstance(pair, list) and len(pair) == 2 and all(integer(v, 0, 2**64 - 1) for v in pair)
        for pair in values), "Invalid input schedule")
    return set(map(tuple, values))


def inventory(lock, objects):
    """Return ordered private cases. Check the existing native partition identities."""
    split = lock["split"]
    fields(split, "rule training teacher_configurations", "Invalid split declaration")
    require(text(split["rule"]) and isinstance(split["teacher_configurations"], list) and
            split["teacher_configurations"], "Missing split or teacher policy")
    for item in split["teacher_configurations"]:
        require(isinstance(objects.json(item), dict), "Invalid teacher configuration")
    require(isinstance(split["training"], list), "Invalid training inventory")
    training_groups, training_bytes = set(), set()
    unknown = False
    for row in split["training"]:
        fields(row, "semantic_sha256 structural_sha256 bytes_sha256", "Invalid training row")
        require(digest(row["semantic_sha256"]) and digest(row["structural_sha256"]), "Invalid training identity")
        training_groups.add(row["structural_sha256"])
        if row["bytes_sha256"] is None:
            unknown = True
        else:
            require(digest(row["bytes_sha256"]), "Invalid training byte identity")
            training_bytes.add(row["bytes_sha256"])
    groups = lock["groups"]
    require(isinstance(groups, list) and 1 <= len(groups) <= 256, "Invalid case schedule")
    cases, seen, public_inputs, private_inputs = {}, set(), set(), set()
    overlap = {"seen": 0, "unseen": 0, "unknown": 0}
    for group in groups:
        fields(group, "case partition feedback private structural_sha256 teacher_bytes_sha256 baseline_c_sha256 "
               "baseline_assembly_sha256", "Invalid case declaration")
        name = group["case"]
        require(label(name) and name not in seen, "Repeated or invalid case label")
        seen.add(name)
        policy = objects.json(group["partition"])
        fields(policy, " ".join(PARTITION_FIELDS), "Invalid native partition")
        require(policy["schema"] == 1 and all(digest(policy[key]) for key in PARTITION_FIELDS[1:4]) and
                all(text(policy[key]) for key in PARTITION_FIELDS[6:]) and
                all(type(policy[key]) is int and policy[key] == lock["budgets"][key]
                    for key in PARTITION_FIELDS[4:6]), "Partition budget or policy differs")
        feedback, private = (objects.json(group[key]) for key in ("feedback", "private"))
        require(all(isinstance(rows, list) and 1 <= len(rows) <= 64 for rows in (feedback, private)) and
                len(feedback) == len(private), "Invalid partition schedule")
        require(sha(compact(feedback)) == policy["feedback_identity"] and
                sha(compact(private)) == policy["scored_identity"], "Ordered partition identity differs")
        for public, hidden in zip(feedback, private):
            p, h = inputs(public), inputs(hidden)
            public_inputs.update(p)
            private_inputs.update(h)
            require(len(h) == 128 and h.isdisjoint(p), "Invalid entropy partition shape or overlap")
            require(all(structural(row) == group["structural_sha256"] for row in (public, hidden)) and
                    group["structural_sha256"] not in training_groups, "Structural split differs")
            # The native semantic ID excludes scalar inputs and buffer values. Only the inputs may
            # change within an exported feedback/private pair.
            require({k: v for k, v in public.items() if k != "inputs"} ==
                    {k: v for k, v in hidden.items() if k != "inputs"}, "Private workload differs")
        code = group["teacher_bytes_sha256"]
        require(code is None or digest(code), "Invalid overlap identity")
        overlap["unknown" if code is None else "seen" if code in training_bytes else
                "unknown" if unknown else "unseen"] += 1
        for key in ("baseline_c_sha256", "baseline_assembly_sha256"):
            objects.get(group[key], MIB)
        cases[name] = (group, sha(compact({key: policy[key] for key in PARTITION_FIELDS})), policy, private)
    require(public_inputs.isdisjoint(private_inputs), "Public and private inputs overlap")
    return cases, overlap


def validate_lock(lock, objects):
    fields(lock, "schema kind split groups entrants host tools budgets proof baseline timing", "Invalid lock")
    require(type(lock["schema"]) is int and lock["schema"] == 1 and
            lock["kind"] == "heldout-leaderboard-lock", "Unsupported lock version")
    host = lock["host"]
    fields(host, "os arch target abi isolation cpu features physical_host_sha256", "Invalid host lock")
    require(host["isolation"] in HOSTS and HOSTS[host["isolation"]] == (host["os"], host["target"], host["abi"]) and
            host["arch"] == "aarch64" and text(host["cpu"]) and digest(host["physical_host_sha256"]) and
            isinstance(host["features"], list) and all(text(v) for v in host["features"]), "Unsupported host or ABI")
    tools = lock["tools"]
    require(isinstance(tools, dict) and tools.keys() == TOOL_NAMES and all(map(digest, tools.values())),
            "Invalid tool lock")
    budget = lock["budgets"]
    fields(budget, "attempt_budget feedback_budget timeout_ms wall_seconds max_storage_mib min_free_mib max_steps",
           "Invalid resource lock")
    for name, low, high in (("attempt_budget", 1, 1000), ("feedback_budget", 0, 1000),
                            ("timeout_ms", 1, 3600000), ("wall_seconds", 1, 3600),
                            ("max_storage_mib", 1, 8192), ("min_free_mib", 0, 8192), ("max_steps", 1, 1000000)):
        require(integer(budget[name], low, high), "Invalid resource bound")
    require(budget["feedback_budget"] <= budget["attempt_budget"], "Feedback budget exceeds attempts")
    proof = lock["proof"]
    fields(proof, "policy checker_sha256 controls", "Invalid proof lock")
    require(isinstance(proof["controls"], list) and all(text(x) for x in proof["controls"]) and
            len(set(proof["controls"])) == len(proof["controls"]) and
            ((proof["policy"] == "none" and proof["checker_sha256"] is None and not proof["controls"]) or
             (proof["policy"] == "exact-artifact" and digest(proof["checker_sha256"]) and proof["controls"])),
            "Unsupported proof policy")
    baseline = lock["baseline"]
    fields(baseline, "name flags wrapper_policy", "Invalid baseline lock")
    require(baseline["name"] == "clang-O2" and baseline["wrapper_policy"] == "native-candidate-v1" and
            isinstance(baseline["flags"], list) and all(text(flag) for flag in baseline["flags"]),
            "Invalid baseline policy")
    entrants = lock["entrants"]
    require(isinstance(entrants, dict) and 1 <= len(entrants) <= 256, "Invalid entrant list")
    for name, model in entrants.items():
        require(label(name), "Invalid entrant identifier")
        fields(model, "model revision prompt_sha256 decoding generation_limits seeds", "Invalid model declaration")
        require(text(model["model"]) and text(model["revision"]) and isinstance(model["decoding"], dict) and
                isinstance(model["generation_limits"], dict) and model["generation_limits"] and
                isinstance(model["seeds"], list) and all(integer(x, 0, 2**64 - 1) for x in model["seeds"]),
                "Incomplete model declaration")
        require(bool(objects.get(model["prompt_sha256"], MIB)), "Empty prompt template")
    return inventory(lock, objects)


def selection(seal, lock, lock_sha, cases, objects):
    fields(seal, "schema kind lock_sha256 ledgers", "Invalid selection seal")
    require(type(seal["schema"]) is int and seal["schema"] == 1 and seal["kind"] == "heldout-leaderboard-seal" and
            seal["lock_sha256"] == lock_sha and isinstance(seal["ledgers"], dict) and
            seal["ledgers"].keys() == lock["entrants"].keys(), "Selection seal differs from lock")
    selected = {}
    for entrant, ledgers in seal["ledgers"].items():
        require(isinstance(ledgers, dict) and ledgers.keys() == cases.keys(), "Incomplete entrant ledger")
        selected[entrant] = {}
        for name, ledger in ledgers.items():
            _, partition_id, policy, _ = cases[name]
            fields(ledger, "comparison_identity submissions feedback_calls finalized", "Invalid comparison ledger")
            attempts = ledger["submissions"]
            calls = ledger["feedback_calls"]
            require(ledger["finalized"] is True and ledger["comparison_identity"] == partition_id and
                    isinstance(attempts, list) and len(attempts) <= policy["attempt_budget"] and
                    integer(calls, 0, policy["feedback_budget"]) and len(attempts) in (calls, calls + 1),
                    "Unsealed selection or attempt charging differs")
            for attempt in attempts:
                fields(attempt, "assembly_sha256 metadata_sha256", "Invalid submission identity")
                objects.get(attempt["assembly_sha256"], MIB)
                if attempt["metadata_sha256"] is not None:
                    objects.get(attempt["metadata_sha256"], MIB)
            if calls and len(attempts) == calls + 1:
                previous, final = attempts[-2:]
                require(final["assembly_sha256"] != previous["assembly_sha256"] or
                        final["metadata_sha256"] is not None and final["metadata_sha256"] != previous["metadata_sha256"],
                        "Reusable final submission consumed an attempt")
            selected[entrant][name] = {"first": attempts[0] if attempts else None,
                                       "final": attempts[-1] if attempts else None,
                                       "attempts": len(attempts), "feedback_calls": calls}
    return selected

"""Define bounded conditional programs, phase plans, and reference execution."""

import hashlib
import itertools
import math

from .profile import (
    Budget, NUMERIC_PROFILE, PROFILE, RNG_PROFILE, canonical, fields, fraction,
    integer, model_identity, require, topology_identity, validate_model,
)


_IR_FIELDS = {"schema", "profile", "numeric_profile", "model_sha256", "topology_sha256", "updates"}
_PLAN_FIELDS = {"schema", "profile", "numeric_profile", "topology_sha256", "initial_memory", "phases"}


def _budget(budget):
    return budget if budget is not None else Budget()


def _fail(condition, detail, stage):
    require(condition, detail, "fail", stage)


def _header(record, expected, label, stage):
    fields(record, expected, label, stage)
    _fail(type(record["schema"]) is int and record["schema"] == 1,
          "The candidate schema differs from the admitted schema.", stage)
    _fail(record["profile"] == PROFILE and record["numeric_profile"] == NUMERIC_PROFILE,
          "The candidate semantic profiles differ from the model.", stage)


def _strides(shape):
    return [math.prod(shape[index + 1:]) for index in range(len(shape))]


def _reads(model, target):
    incident = {name for factor in model["factors"] if target in factor["scope"]
                for name in factor["scope"] if name != target}
    return [variable["id"] for variable in model["variables"] if variable["id"] in incident]


def _state(model, metadata, state, stage):
    require(type(state) is list and len(state) == len(metadata["variables"]),
            "A state must contain one index for each original variable.", stage=stage)
    for position, dimension in enumerate(metadata["dimensions"]):
        require(type(state[position]) is int and 0 <= state[position] < dimension,
                "A state index lies outside its original domain.", stage=stage)
    for name, label in model["evidence"].items():
        require(metadata["domains"][name][state[metadata["indices"][name]]] == label,
                "A state contradicts the model evidence.", stage=stage)
    return state


def _states(model, metadata, budget):
    result = []
    for assignment in itertools.product(*(range(size) for size in metadata["dimensions"])):
        budget.tick(stage="states")
        if all(metadata["domains"][name][assignment[metadata["indices"][name]]] == label
               for name, label in model["evidence"].items()):
            result.append(list(assignment))
    return result


def compile_program(model, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    updates = []
    for target in metadata["free_variables"]:
        terms = []
        for factor in model["factors"]:
            budget.tick(stage="program")
            if target not in factor["scope"]:
                continue
            shape = [len(metadata["domains"][name]) for name in factor["scope"]]
            terms.append({"op": "lookup", "factor": factor["id"], "scope": list(factor["scope"]),
                          "shape": shape, "strides": _strides(shape),
                          "table": [list(value) for value in factor["table"]]})
        updates.append({"target": target, "domain": list(metadata["domains"][target]),
                        "read_set": _reads(model, target), "write_set": [target],
                        "expression": {"op": "normalize_products", "terms": terms}})
    return {"schema": 1, "profile": PROFILE, "numeric_profile": NUMERIC_PROFILE,
            "model_sha256": model_identity(model), "topology_sha256": topology_identity(model),
            "updates": updates}


def _validate_ir(model, ir, metadata, budget):
    stage = "program"
    _header(ir, _IR_FIELDS, "conditional IR", stage)
    _fail(ir["model_sha256"] == model_identity(model),
          "The conditional IR belongs to different parameters.", stage)
    _fail(ir["topology_sha256"] == topology_identity(model),
          "The conditional IR belongs to a different topology.", stage)
    updates = ir["updates"]
    require(type(updates) is list and len(updates) <= len(metadata["free_variables"]),
            "The conditional update inventory exceeds its admitted bound.", stage=stage)
    result = {}
    for update in updates:
        budget.tick(stage=stage)
        fields(update, {"target", "domain", "read_set", "write_set", "expression"}, "update", stage)
        target = update["target"]
        _fail(type(target) is str and target in metadata["free_variables"] and target not in result,
              "The conditional update target is absent, fixed, or repeated.", stage)
        _fail(update["domain"] == list(metadata["domains"][target]),
              "The conditional domain labels differ from the original order.", stage)
        reads = update["read_set"]
        _fail(type(reads) is list and all(type(name) is str for name in reads)
              and len(reads) == len(set(reads)) and set(reads) == set(_reads(model, target)),
              "The conditional read set differs from original factor incidence.", stage)
        _fail(update["write_set"] == [target], "The conditional write set is incomplete or different.", stage)
        expression = update["expression"]
        fields(expression, {"op", "terms"}, "conditional expression", stage)
        _fail(expression["op"] == "normalize_products", "The conditional expression uses a different operation.", stage)
        terms = expression["terms"]
        expected = {factor["id"]: factor for factor in model["factors"] if target in factor["scope"]}
        require(type(terms) is list and len(terms) <= len(model["factors"]),
                "The conditional term inventory exceeds its admitted bound.", stage=stage)
        seen = set()
        for term in terms:
            budget.tick(stage=stage)
            fields(term, {"op", "factor", "scope", "shape", "strides", "table"}, "lookup term", stage)
            name = term["factor"]
            _fail(type(name) is str and name in expected and name not in seen,
                  "A conditional lookup has an absent or repeated incident factor.", stage)
            seen.add(name)
            original = expected[name]
            shape = [len(metadata["domains"][item]) for item in original["scope"]]
            _fail(term["op"] == "lookup" and term["scope"] == original["scope"]
                  and term["shape"] == shape and term["strides"] == _strides(shape)
                  and all(type(value) is int for value in term["shape"] + term["strides"]),
                  "A lookup scope, shape, or index map differs from the original factor.", stage)
            table = term["table"]
            _fail(type(table) is list and len(table) == len(original["table"]),
                  "A lookup table has a different number of cells.", stage)
            for actual, wanted in zip(table, original["table"]):
                _fail(fraction(actual, budget, positive=True, stage=stage)
                      == fraction(wanted, budget, positive=True, stage=stage),
                      "A lookup table differs from its bound original parameter.", stage)
        _fail(seen == set(expected), "The conditional expression omits an incident factor.", stage)
        result[target] = update
    _fail(set(result) == set(metadata["free_variables"]),
          "The conditional program omits a free variable update.", stage)
    return result


def _evaluate(metadata, update, state, budget):
    weights = []
    target_position = metadata["indices"][update["target"]]
    for candidate in range(len(update["domain"])):
        weight = budget.rational(1, "conditional")
        for term in update["expression"]["terms"]:
            index = 0
            for name, stride in zip(term["scope"], term["strides"]):
                position = metadata["indices"][name]
                index += (candidate if position == target_position else state[position]) * stride
                budget.tick(stage="conditional")
            value = fraction(term["table"][index], budget, positive=True, stage="conditional")
            weight = budget.mul(weight, value, "conditional")
        weights.append(weight)
    total = budget.rational(0, "conditional")
    for weight in weights:
        total = budget.add(total, weight, "conditional")
    return [budget.div(weight, total, "conditional") for weight in weights]


def evaluate_update(model, ir, target, state, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    updates = _validate_ir(model, ir, metadata, budget)
    require(type(target) is str and target in updates, "The requested update target is absent.", stage="conditional")
    _state(model, metadata, state, "conditional")
    return _evaluate(metadata, updates[target], state, budget)


def check_program(model, ir, oracle, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    updates = _validate_ir(model, ir, metadata, budget)
    require(type(oracle) is dict, "The conditional check needs independent oracle data.", stage="conditional")
    _fail(oracle.get("model_sha256") == model_identity(model)
          and oracle.get("topology_sha256") == topology_identity(model),
          "The oracle data belongs to a different model.", "conditional")
    states = _states(model, metadata, budget)
    _fail(oracle.get("states") == states, "The oracle state inventory differs from the admitted assignments.", "conditional")
    conditionals = oracle.get("conditionals")
    _fail(type(conditionals) is dict and set(conditionals) == set(updates),
          "The oracle conditional inventory differs from the free variables.", "conditional")
    checked = 0
    for target, update in updates.items():
        rows = conditionals[target]
        _fail(type(rows) is list and len(rows) == len(states),
              "The oracle conditional rows do not cover every assignment.", "conditional")
        for state, wanted in zip(states, rows):
            _fail(type(wanted) is list and len(wanted) == len(update["domain"]),
                  "An oracle conditional row has a different domain size.", "conditional")
            actual = _evaluate(metadata, update, state, budget)
            expected = [budget.rational(value, "conditional") for value in wanted]
            _fail(actual == expected, "A candidate conditional differs from the independent oracle.", "conditional")
            checked += 1
    return {"status": "pass", "model_sha256": model_identity(model),
            "topology_sha256": topology_identity(model), "conditionals_checked": checked,
            "updates": len(updates)}


def make_plan(model, phases=None, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    if phases is None:
        phases = []
        for target in metadata["free_variables"]:
            for phase in phases:
                budget.tick(stage="plan")
                if not any(target in factor["scope"] and any(name in factor["scope"] for name in phase)
                           for factor in model["factors"]):
                    phase.append(target)
                    break
            else:
                phases.append([target])
    require(type(phases) is list and 1 <= len(phases) <= len(metadata["free_variables"]),
            "The phase proposal exceeds its admitted bound.", stage="plan")
    records = []
    for position, targets in enumerate(phases):
        require(type(targets) is list and 1 <= len(targets) <= len(metadata["free_variables"])
                and all(type(name) is str and name in metadata["free_variables"] for name in targets),
                "A phase proposal needs admitted free variable targets.", stage="plan")
        reads = {name for target in targets for name in _reads(model, target)}
        operations = [{"op": "snapshot", "reads": [name for name in metadata["variables"] if name in reads]}]
        operations.extend({"op": "draw", "target": name} for name in targets)
        operations.append({"op": "commit", "writes": list(targets)})
        records.append({"id": position, "targets": list(targets), "operations": operations})
    plan = {"schema": 1, "profile": PROFILE, "numeric_profile": NUMERIC_PROFILE,
            "topology_sha256": topology_identity(model),
            "initial_memory": "initial_labels_at_version_zero", "phases": records}
    _validate_plan(model, plan, metadata, budget)
    return plan


def _names(value, admitted, label):
    _fail(type(value) is list and len(value) <= len(admitted)
          and all(type(name) is str and name in admitted for name in value)
          and len(set(value)) == len(value), f"The {label} inventory is absent, repeated, or outside the model.", "plan")
    return value


def _validate_plan(model, plan, metadata, budget):
    stage = "plan"
    _header(plan, _PLAN_FIELDS, "phase plan", stage)
    _fail(plan["topology_sha256"] == topology_identity(model),
          "The phase plan belongs to a different topology.", stage)
    _fail(plan["initial_memory"] == "initial_labels_at_version_zero",
          "The phase plan does not define the initial source cache.", stage)
    phases = plan["phases"]
    _fail(type(phases) is list and 1 <= len(phases) <= len(metadata["free_variables"]),
          "The phase inventory exceeds its admitted bound.", stage)
    inventory = []
    for position, phase in enumerate(phases):
        budget.tick(stage=stage)
        fields(phase, {"id", "targets", "operations"}, "phase", stage)
        _fail(type(phase["id"]) is int and phase["id"] == position,
              "The phase identity differs from its ordered position.", stage)
        targets = _names(phase["targets"], metadata["free_variables"], "phase target")
        _fail(bool(targets), "An empty phase does not update a target.", stage)
        inventory.extend(targets)
        for factor in model["factors"]:
            budget.tick(stage=stage)
            _fail(sum(name in targets for name in factor["scope"]) <= 1,
                  "A phase couples targets through an original factor scope.", stage)
        operations = phase["operations"]
        _fail(type(operations) is list and bool(operations),
              "The phase operation inventory is absent or empty.", stage)
        require(len(operations) <= budget.limits["max_trace_steps"],
                "The phase operation budget is exhausted.", "exhausted", stage)
        for operation in operations:
            budget.tick(stage=stage)
            require(type(operation) is dict and type(operation.get("op")) is str,
                    "A phase operation needs an operation identity.", stage=stage)
            op = operation["op"]
            if op == "snapshot":
                fields(operation, {"op", "reads"}, "snapshot operation", stage)
                _names(operation["reads"], metadata["variables"], "snapshot source")
            elif op == "draw":
                fields(operation, {"op", "target"}, "draw operation", stage)
                _fail(type(operation["target"]) is str and operation["target"] in targets,
                      "A draw targets a variable outside its phase.", stage)
            elif op == "commit":
                fields(operation, {"op", "writes"}, "commit operation", stage)
                _names(operation["writes"], metadata["free_variables"], "commit target")
            else:
                _fail(False, "A phase contains an unsupported memory operation.", stage)
    _fail(len(inventory) == len(metadata["free_variables"])
          and len(set(inventory)) == len(inventory) and set(inventory) == set(metadata["free_variables"]),
          "The phase inventory does not update each free variable exactly once.", stage)
    versions = {name: 0 for name in metadata["variables"]}
    cache_versions = dict(versions)
    for _ in range(2):
        for phase in phases:
            pending = set()
            committed = False
            for operation in phase["operations"]:
                budget.tick(stage=stage)
                if operation["op"] == "snapshot":
                    for name in operation["reads"]:
                        cache_versions[name] = versions[name]
                elif operation["op"] == "draw":
                    target = operation["target"]
                    _fail(not committed and target not in pending,
                          "A draw repeats a target or follows its phase commit.", stage)
                    for name in _reads(model, target):
                        _fail(cache_versions[name] == versions[name],
                              "A draw reads a stale cached source version.", stage)
                    pending.add(target)
                else:
                    _fail(not committed and pending == set(phase["targets"]),
                          "A phase commit occurs before all required draws.", stage)
                    _fail(set(operation["writes"]) == pending,
                          "A phase commit writes different or incomplete targets.", stage)
                    for name in operation["writes"]:
                        versions[name] += 1
                    committed = True
            _fail(committed, "A phase omits its pending update commit.", stage)
    return phases


def check_plan(model, ir, plan, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    _validate_ir(model, ir, metadata, budget)
    phases = _validate_plan(model, plan, metadata, budget)
    return {"status": "pass", "topology_sha256": topology_identity(model),
            "phases": len(phases), "updates": len(metadata["free_variables"]),
            "version_sweeps_checked": 2}


def _matrix(size, budget):
    budget.reserve_matrix(size * size, "transition")
    zero = budget.rational(0, "transition")
    return [[zero for _ in range(size)] for _ in range(size)]


def _phase_matrix(metadata, updates, phase, states, positions, budget):
    matrix = _matrix(len(states), budget)
    for row, source in enumerate(states):
        cache = list(source)
        pending = {}
        for operation in phase["operations"]:
            budget.tick(stage="transition")
            if operation["op"] == "snapshot":
                for name in operation["reads"]:
                    cache[metadata["indices"][name]] = source[metadata["indices"][name]]
            elif operation["op"] == "draw":
                target = operation["target"]
                pending[target] = _evaluate(metadata, updates[target], cache, budget)
            else:
                writes = operation["writes"]
                choices = [range(len(pending[name])) for name in writes]
                for assignment in itertools.product(*choices):
                    destination = list(source)
                    probability = budget.rational(1, "transition")
                    for name, choice in zip(writes, assignment):
                        destination[metadata["indices"][name]] = choice
                        probability = budget.mul(probability, pending[name][choice], "transition")
                    column = positions[tuple(destination)]
                    matrix[row][column] = budget.add(matrix[row][column], probability, "transition")
    return matrix


def build_transitions(model, ir, plan, states, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    updates = _validate_ir(model, ir, metadata, budget)
    phases = _validate_plan(model, plan, metadata, budget)
    expected = _states(model, metadata, budget)
    _fail(type(states) is list and states == expected,
          "Transition states must contain every admitted assignment in original order.", "transition")
    positions = {tuple(state): index for index, state in enumerate(states)}
    matrices = [_phase_matrix(metadata, updates, phase, states, positions, budget) for phase in phases]
    sweep = _matrix(len(states), budget)
    one = budget.rational(1, "transition")
    for position in range(len(states)):
        sweep[position][position] = one
    for phase_matrix in matrices:
        result = _matrix(len(states), budget)
        for row, left in enumerate(sweep):
            for middle, first in enumerate(left):
                budget.tick(stage="transition")
                if first == 0:
                    continue
                for column, second in enumerate(phase_matrix[middle]):
                    budget.tick(stage="transition")
                    if second != 0:
                        result[row][column] = budget.add(
                            result[row][column], budget.mul(first, second, "transition"), "transition")
        sweep = result
    return {"phases": matrices, "sweep": sweep}


class _Retention:
    def __init__(self, budget):
        self.budget = budget
        self.bytes = 0

    def retain(self, value):
        self.budget.tick(stage="trace")
        self.bytes += len(canonical(value))
        require(self.bytes <= self.budget.limits["retained_bytes"],
                "The retained trace byte budget is exhausted.", "exhausted", "trace")


def _random_choice(probabilities, seed, sweep, phase, variable, budget, retention):
    stage = "random"
    denominator = 1
    for probability in probabilities:
        budget.rational(probability, stage)
        denominator = int(budget.rational(
            (denominator // math.gcd(denominator, probability.denominator)) * probability.denominator, stage))
    weights = [int(budget.rational(probability.numerator * (denominator // probability.denominator), stage))
               for probability in probabilities]
    total = 0
    for weight in weights:
        total = int(budget.add(total, weight, stage))
    require(total > 0, "The random mapping needs positive total integer weight.", stage=stage)
    width = (total - 1).bit_length()
    byte_width = (width + 7) // 8
    attempts = []
    attempt = 0
    while True:
        require(attempt < budget.limits["max_trace_steps"],
                "The random rejection budget is exhausted.", "exhausted", stage)
        budget.tick(stage=stage)
        blocks = []
        data = bytearray()
        for block in range((byte_width + 31) // 32):
            budget.tick(stage=stage)
            key = {"rng_profile": RNG_PROFILE, "seed": seed, "sweep": sweep, "phase": phase,
                   "variable": variable, "attempt": attempt, "block": block}
            digest = hashlib.sha256(b"compiler-lab-finite-gibbs-v1\x00" + canonical(key)).digest()
            data.extend(digest)
            blocks.append({"block": block, "key": key, "sha256": digest.hex()})
        proposal = int.from_bytes(data[:byte_width], "big") & ((1 << width) - 1)
        accepted = proposal < total
        record = {"attempt": attempt, "blocks": blocks, "proposal": proposal, "accepted": accepted}
        retention.retain(record)
        attempts.append(record)
        if accepted:
            break
        attempt += 1
    cumulative = 0
    for index, weight in enumerate(weights):
        cumulative = int(budget.add(cumulative, weight, stage))
        if proposal < cumulative:
            return index, {"rng_profile": RNG_PROFILE, "integer_weights": weights, "total_weight": total,
                           "bit_width": width, "byte_width": byte_width, "attempts": attempts,
                           "accepted_integer": proposal, "selected_index": index}
    require(False, "The accepted random integer has no categorical interval.", stage=stage)


def _labels(metadata, state):
    return {name: metadata["domains"][name][state[position]]
            for position, name in enumerate(metadata["variables"])}


def interpret(model, ir, plan, seed, sweeps, initial=None, budget=None):
    budget = _budget(budget)
    metadata = validate_model(model, budget)
    updates = _validate_ir(model, ir, metadata, budget)
    phases = _validate_plan(model, plan, metadata, budget)
    integer(seed, "seed")
    integer(sweeps, "sweeps")
    require(sweeps * len(metadata["free_variables"]) <= budget.limits["max_trace_steps"],
            "The seeded trace update budget is exhausted.", "exhausted", "trace")
    if initial is None:
        state = [0 for _ in metadata["variables"]]
        for name, label in model["evidence"].items():
            state[metadata["indices"][name]] = metadata["domains"][name].index(label)
    else:
        _state(model, metadata, initial, "trace")
        state = list(initial)
    initial_state = list(state)
    versions = {name: 0 for name in metadata["variables"]}
    cache_versions = dict(versions)
    cache = list(state)
    trace = []
    retention = _Retention(budget)
    for sweep in range(sweeps):
        for phase in phases:
            before = _labels(metadata, state)
            source_versions = dict(versions)
            cached_reads = {}
            conditionals = {}
            random_mapping = {}
            pending = {}
            effects = []
            operation_trace = []
            committed = False
            for operation in phase["operations"]:
                budget.tick(stage="trace")
                if operation["op"] == "snapshot":
                    refreshed = {}
                    for name in operation["reads"]:
                        position = metadata["indices"][name]
                        cache[position] = state[position]
                        cache_versions[name] = versions[name]
                        refreshed[name] = {"label": metadata["domains"][name][cache[position]],
                                           "source_version": versions[name]}
                    operation_trace.append({"op": "snapshot", "reads": refreshed})
                elif operation["op"] == "draw":
                    target = operation["target"]
                    _fail(not committed and target not in pending,
                          "A reference draw repeats a target or follows its commit.", "trace")
                    reads = {}
                    for name in updates[target]["read_set"]:
                        _fail(cache_versions[name] == versions[name],
                              "A reference draw reads a stale source cache.", "trace")
                        reads[name] = {"label": metadata["domains"][name][cache[metadata["indices"][name]]],
                                       "cached_version": cache_versions[name], "source_version": versions[name]}
                    probabilities = _evaluate(metadata, updates[target], cache, budget)
                    chosen, mapping = _random_choice(probabilities, seed, sweep, phase["id"], target, budget, retention)
                    pending[target] = chosen
                    cached_reads[target] = reads
                    conditionals[target] = probabilities
                    mapping["selected_label"] = metadata["domains"][target][chosen]
                    random_mapping[target] = mapping
                    operation_trace.append({"op": "draw", "target": target, "chosen_index": chosen,
                                            "chosen_label": metadata["domains"][target][chosen]})
                else:
                    _fail(not committed and set(pending) == set(phase["targets"])
                          and set(operation["writes"]) == set(pending),
                          "A reference commit does not contain all phase draws.", "trace")
                    for name in operation["writes"]:
                        position = metadata["indices"][name]
                        effects.append({"target": name, "before": metadata["domains"][name][state[position]],
                                        "after": metadata["domains"][name][pending[name]],
                                        "version_before": versions[name], "version_after": versions[name] + 1})
                    for name in operation["writes"]:
                        state[metadata["indices"][name]] = pending[name]
                        versions[name] += 1
                    committed = True
                    operation_trace.append({"op": "commit", "writes": list(operation["writes"])})
                retention.retain(operation_trace[-1])
            row = {"sweep": sweep, "phase": phase["id"], "before": before, "after": _labels(metadata, state),
                   "source_versions": source_versions, "cached_reads": cached_reads, "conditionals": conditionals,
                   "random_mapping": random_mapping,
                   "pending_updates": {name: {"index": value, "label": metadata["domains"][name][value]}
                                       for name, value in pending.items()},
                   "commit_effects": effects, "operations": operation_trace}
            retention.retain(row)
            trace.append(row)
    result = {"schema": 1, "rng_profile": RNG_PROFILE, "seed": seed, "sweeps": sweeps,
              "initial": initial_state, "final": list(state), "trace": trace}
    require(len(canonical(result)) <= budget.limits["retained_bytes"],
            "The retained execution record exceeds its byte budget.", "exhausted", "trace")
    return result

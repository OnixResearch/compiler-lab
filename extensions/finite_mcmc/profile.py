"""Define bounded positive-rational categorical models and exact arithmetic."""

from fractions import Fraction
import hashlib
import json
import math
import re
import time

PROFILE = "compiler-lab-finite-gibbs-v1"
NUMERIC_PROFILE = "positive-rational-v1"
NORMALIZATION = "joint-product-conditioned-v1"
RNG_PROFILE = "sha256-counter-rejection-v1"
DEFAULT_LIMITS = {
    "max_states": 256,
    "max_table_cells": 4096,
    "max_matrix_cells": 262144,
    "max_steps": 2000000,
    "max_fraction_bits": 256,
    "max_trace_steps": 4096,
    "timeout_seconds": 30,
    "input_bytes": 1048576,
    "retained_bytes": 16777216,
    "max_files": 4096,
}
CAPS = {**DEFAULT_LIMITS, "max_steps": 10000000, "max_fraction_bits": 1024,
        "max_trace_steps": 65536, "timeout_seconds": 300, "retained_bytes": 67108864}
_IDENTIFIER = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,47}\Z")


class Problem(ValueError):
    def __init__(self, outcome, detail, stage="admission"):
        super().__init__(detail)
        self.outcome = outcome
        self.stage = stage


def require(condition, detail, outcome="invalid", stage="admission"):
    if not condition:
        raise Problem(outcome, detail, stage)


def fields(value, expected, label, stage="admission"):
    require(type(value) is dict and set(value) == set(expected),
            f"The {label} fields differ from the frozen profile.", stage=stage)


def integer(value, label, minimum=0, maximum=(1 << 64) - 1):
    require(type(value) is int and minimum <= value <= maximum,
            f"The {label} integer exceeds its declared range.")
    return value


def identifier(value, label):
    require(type(value) is str and _IDENTIFIER.fullmatch(value) is not None,
            f"The {label} needs a bounded ASCII identity.")
    return value


def validate_limits(limits=None):
    require(limits is None or type(limits) is dict, "The limits must be an object.")
    require(limits is None or set(limits) <= set(DEFAULT_LIMITS), "The limits contain an unknown budget.")
    result = {**DEFAULT_LIMITS, **(limits or {})}
    minimums = {"retained_bytes": 65536, "max_files": 2}
    for name, value in result.items():
        integer(value, name, minimums.get(name, 1), CAPS[name])
    return result


class Budget:
    def __init__(self, limits=None):
        self.limits = validate_limits(limits)
        self.steps = 0
        self.matrix_cells = 0
        self.fraction_bits = 0
        self.started = time.monotonic()

    def tick(self, count=1, stage="arithmetic"):
        self.steps += count
        require(self.steps <= self.limits["max_steps"], "The exact work budget is exhausted.", "exhausted", stage)
        require(time.monotonic() - self.started <= self.limits["timeout_seconds"],
                "The exact stage reached its command deadline.", "timeout", stage)

    def rational(self, value, stage="arithmetic"):
        self.tick(stage=stage)
        require(type(value) is int or isinstance(value, Fraction),
                "The exact numeric profile rejects nonrational values.", "unsupported", stage)
        result = Fraction(value)
        bits = max(abs(result.numerator).bit_length(), result.denominator.bit_length())
        self.fraction_bits = max(bits, self.fraction_bits)
        require(bits <= self.limits["max_fraction_bits"], "The exact rational bit budget is exhausted.", "exhausted", stage)
        return result

    def add(self, left, right, stage="arithmetic"):
        return self.rational(self.rational(left, stage) + self.rational(right, stage), stage)

    def sub(self, left, right, stage="arithmetic"):
        return self.rational(self.rational(left, stage) - self.rational(right, stage), stage)

    def mul(self, left, right, stage="arithmetic"):
        return self.rational(self.rational(left, stage) * self.rational(right, stage), stage)

    def div(self, left, right, stage="arithmetic"):
        require(right != 0, "An exact normalization denominator is zero.", "invalid", stage)
        return self.rational(self.rational(left, stage) / self.rational(right, stage), stage)

    def reserve_matrix(self, cells, stage="transition"):
        integer(cells, "matrix cells")
        self.matrix_cells += cells
        require(self.matrix_cells <= self.limits["max_matrix_cells"], "The exact matrix budget is exhausted.", "exhausted", stage)
        self.tick(cells, stage)

    def summary(self):
        return {"steps": self.steps, "matrix_cells": self.matrix_cells,
                "fraction_bits": self.fraction_bits, "limits": self.limits}


def fraction(pair, budget, positive=False, stage="admission"):
    require(type(pair) is list and len(pair) == 2 and all(type(value) is int for value in pair),
            "A rational value needs two integer fields.", stage=stage)
    numerator, denominator = pair
    require(denominator > 0 and numerator >= 0, "Rational weights cannot be negative or have a nonpositive denominator.", stage=stage)
    if positive:
        require(numerator > 0, "Zero-weight constraints need a separate numeric profile.", "unsupported", stage)
    require(max(numerator.bit_length(), denominator.bit_length()) <= budget.limits["max_fraction_bits"],
            "The input rational bit budget is exhausted.", "exhausted", stage)
    return budget.rational(Fraction(numerator, denominator), stage)


def json_ready(value):
    if isinstance(value, Fraction):
        return [value.numerator, value.denominator]
    if isinstance(value, dict):
        return {key: json_ready(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [json_ready(item) for item in value]
    return value


def canonical(value):
    return json.dumps(json_ready(value), sort_keys=True, separators=(",", ":"), ensure_ascii=True, allow_nan=False).encode()


def identity(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def model_identity(model):
    return identity(model)


def topology_identity(model):
    return identity({"schema": model["schema"], "profile": model["profile"],
                     "numeric_profile": model["numeric_profile"], "normalization": model["normalization"],
                     "variables": model["variables"],
                     "factors": [{"id": factor["id"], "scope": factor["scope"]} for factor in model["factors"]],
                     "evidence_variables": sorted(model["evidence"])})


def validate_model(model, budget=None):
    budget = budget or Budget()
    fields(model, {"schema", "profile", "numeric_profile", "normalization", "parameter_version", "variables", "factors", "evidence"}, "model")
    require(type(model["schema"]) is int and model["schema"] == 1, "The model schema must be one.")
    require(model["profile"] == PROFILE and model["numeric_profile"] == NUMERIC_PROFILE
            and model["normalization"] == NORMALIZATION, "The model uses an unsupported semantic or numeric profile.", "unsupported")
    identifier(model["parameter_version"], "parameter version")
    variables = model["variables"]
    require(type(variables) is list and 1 <= len(variables) <= 8, "The model needs one through eight variables.", "unsupported")
    names, domains, dimensions = [], {}, []
    for variable in variables:
        fields(variable, {"id", "domain"}, "variable")
        name = identifier(variable["id"], "variable")
        require(name not in domains, "The model repeats a variable identity.")
        labels = variable["domain"]
        require(type(labels) is list and 1 <= len(labels) <= 256, "A categorical domain exceeds its supported bound.", "unsupported")
        require(all(type(label) is str and 1 <= len(label) <= 48 and "\x00" not in label for label in labels),
                "Categorical labels need bounded nonempty strings.")
        require(len(set(labels)) == len(labels), "A categorical domain repeats a label.")
        names.append(name)
        domains[name] = tuple(labels)
        dimensions.append(len(labels))
    count = math.prod(dimensions)
    require(count <= budget.limits["max_states"], "The joint state enumeration budget is exhausted.", "exhausted")
    factors = model["factors"]
    require(type(factors) is list and len(factors) <= 64, "The factor inventory exceeds its supported bound.", "unsupported")
    seen, cells = set(), 0
    for factor in factors:
        fields(factor, {"id", "scope", "table"}, "factor")
        name = identifier(factor["id"], "factor")
        require(name not in seen, "The model repeats a factor identity.")
        seen.add(name)
        scope = factor["scope"]
        require(type(scope) is list and 1 <= len(scope) <= 2 and all(type(item) is str for item in scope),
                "Only ordered unary and pairwise factor scopes are supported.", "unsupported")
        require(len(set(scope)) == len(scope) and all(item in domains for item in scope), "A factor scope repeats or names an absent variable.")
        size = math.prod(len(domains[item]) for item in scope)
        table = factor["table"]
        require(type(table) is list and len(table) == size, "A factor table does not match its ordered scope dimensions.")
        cells += size
        require(cells <= budget.limits["max_table_cells"], "The factor table budget is exhausted.", "exhausted")
        for weight in table:
            fraction(weight, budget, positive=True)
    evidence = model["evidence"]
    require(type(evidence) is dict and all(name in domains and label in domains[name] for name, label in evidence.items()),
            "The evidence names an absent variable or label.")
    free = tuple(name for name in names if name not in evidence)
    require(free, "A fully conditioned model has no supported sampler update.", "unsupported")
    conditioned_count = math.prod(len(domains[name]) for name in free)
    return {"variables": tuple(names), "domains": domains, "dimensions": tuple(dimensions),
            "indices": {name: index for index, name in enumerate(names)}, "free_variables": free,
            "full_state_count": count, "state_count": conditioned_count, "table_cells": cells}

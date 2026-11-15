"""Define the finite U8 tensor-lifetime profile and explicit work bounds."""

import hashlib
import json
import re
import time

PROFILE = "compiler-lab-tensor-memory-u8-v1"
DEFAULT_LIMITS = {
    "max_owners": 8,
    "max_views": 16,
    "max_nodes": 8,
    "max_events": 64,
    "max_cells": 64,
    "max_input_rows": 64,
    "max_steps": 200000,
    "max_trace_bytes": 8388608,
    "timeout_seconds": 30,
    "input_bytes": 1048576,
    "retained_bytes": 16777216,
    "max_files": 4096,
}
CAPS = {**DEFAULT_LIMITS, "max_owners": 16, "max_views": 32, "max_nodes": 16,
        "max_events": 256, "max_cells": 256, "max_input_rows": 256,
        "max_steps": 2000000, "max_trace_bytes": 33554432,
        "timeout_seconds": 300, "retained_bytes": 134217728}
IDENTIFIER = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,47}\Z")


class Problem(ValueError):
    def __init__(self, outcome, detail, stage="admission"):
        super().__init__(detail)
        self.outcome, self.stage = outcome, stage


def require(condition, detail, outcome="invalid", stage="admission"):
    if not condition:
        raise Problem(outcome, detail, stage)


def fields(value, expected, label, stage="admission"):
    require(type(value) is dict and set(value) == set(expected),
            f"The {label} fields differ from the frozen profile.", stage=stage)


def integer(value, label, minimum=0, maximum=255):
    require(type(value) is int and minimum <= value <= maximum,
            f"The {label} integer exceeds its declared range.")
    return value


def identifier(value, label):
    require(type(value) is str and IDENTIFIER.fullmatch(value) is not None,
            f"The {label} needs a bounded ASCII identity.")
    return value


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def identity(value):
    return hashlib.sha256(canonical(value)).hexdigest()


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
        self.steps, self.trace_bytes = 0, 0
        self.started = time.monotonic()

    def tick(self, count=1, stage="checking"):
        self.steps += count
        require(self.steps <= self.limits["max_steps"], "The exact work budget is exhausted.", "exhausted", stage)
        require(time.monotonic() - self.started <= self.limits["timeout_seconds"],
                "The exact-stage deadline is exhausted.", "exhausted", stage)

    def retain(self, value, stage="execution"):
        self.trace_bytes += len(canonical(value))
        require(self.trace_bytes <= self.limits["max_trace_bytes"],
                "The trace byte budget is exhausted.", "exhausted", stage)
        self.tick(stage=stage)

    def summary(self):
        return {"steps": self.steps, "trace_bytes": self.trace_bytes, "limits": self.limits}

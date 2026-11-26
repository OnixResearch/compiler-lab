#!/usr/bin/env python3
"""Compare alternative schedules of a bounded independent-effect graph."""

import hashlib
import json
from pathlib import Path

INITIAL = {"A": 1, "B": 2}
OBSERVED = {"A": 2, "B": 3}


def schedule(order):
    state = dict(INITIAL)
    state["ra"] = 0
    state["rb"] = 0
    for node in order:
        if node == "read_a":
            state["ra"] = state["A"]
        elif node == "read_b":
            state["rb"] = state["B"]
        elif node == "write_a":
            state["A"] = state["ra"] + 1
        elif node == "write_b":
            state["B"] = state["rb"] + 1
    return {"A": state["A"], "B": state["B"]}


SCHEDULES = {
    "reads_first": ["read_a", "read_b", "write_a", "write_b"],
    "interleaved": ["read_a", "write_a", "read_b", "write_b"],
    "reversed": ["read_b", "read_a", "write_b", "write_a"],
}
CONTROL = {"write_a_before_read": ["write_a", "read_a", "read_b", "write_b"]}


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


receipt = {
    "schema": 1,
    "issue": 211,
    "initial": INITIAL,
    "observed": OBSERVED,
    "independent_schedules": {},
    "controls": {},
}
outcome = "pass"
for name, order in SCHEDULES.items():
    final = schedule(order)
    receipt["independent_schedules"][name] = {
        "order": order,
        "final": final,
        "frame_matches": final == OBSERVED,
        "sha256": digest(final),
    }
    if final != OBSERVED:
        outcome = "fail"
for name, order in CONTROL.items():
    final = schedule(order)
    receipt["controls"][name] = {
        "order": order,
        "final": final,
        "detected": final != OBSERVED,
    }
    if final == OBSERVED:
        outcome = "fail"
receipt["outcome"] = outcome
Path("validation/effect_independence/receipt.json").write_text(
    json.dumps(receipt, indent=2) + "\n"
)
print(json.dumps({"outcome": outcome}))

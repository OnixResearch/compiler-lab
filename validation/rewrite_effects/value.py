"""Check final-word value equality without the rule matcher or effect analysis."""

import hashlib
import json


MASK = (1 << 64) - 1
RULE = "xor-cancel-u64"


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def digest(value):
    return hashlib.sha256(canonical(value).encode("utf-8")).hexdigest()


def normal_form(term):
    """Represent each of the 64 bits by parity of x, y, and a constant bit."""
    if (set(term) != {"schema", "steps", "return"} or term["schema"] != 1
            or term["return"] != "acc"):
        raise ValueError("The value checker requires a scalar schema 1 term.")
    y_parity = 0
    constant = 0
    for step in term["steps"]:
        if (set(step) - {"kind", "op", "immediate", "operand", "wide"}
                or step.get("kind") != "scalar" or step.get("op") != "xor"
                or step.get("operand", "mixed") != "mixed"
                or step.get("wide", False) is not False):
            raise ValueError("The value checker supports only mixed XOR steps.")
        immediate = step.get("immediate")
        if type(immediate) is not int or not 0 <= immediate <= MASK:
            raise ValueError("The XOR immediate must be a u64 word.")
        y_parity ^= 1
        constant ^= immediate
    # Case returns acc ^ rotl(y, 17) in schema 1. The rotate is a common term.
    return {"x": 1, "y": y_parity, "rotl_y_17": 1, "constant": constant}


def check(request):
    """Derive evidence for the exact pair. No supplied verdict is an input."""
    original = normal_form(request["original"])
    candidate = normal_form(request["candidate"])
    return {
        "checker": "xor-parity-over-u64-v1",
        "scope": "scalar-schema-1-final-word",
        "binding": digest(request),
        "original": original,
        "candidate": candidate,
        "equal": original == candidate,
    }

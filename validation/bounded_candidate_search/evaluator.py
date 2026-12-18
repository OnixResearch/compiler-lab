"""Compile JSON terms to a bounded stack program over unsigned 32-bit words."""

import hashlib
import json
from pathlib import Path

WORD_MASK = (1 << 32) - 1
MAX_BYTES = 1024
MAX_DEPTH = 12
MAX_NODES = 63
# (opcode, word operands, structural weight)
OPERATIONS = (
    ("x", 0, 1), ("y", 0, 1), ("const", 0, 1),
    ("add", 2, 1), ("sub", 2, 1), ("xor", 2, 1), ("mul", 2, 3),
)
TASKS = (
    ("identity", "Return x."),
    ("sum", "Return x + y modulo 2**32."),
)


class InvalidTerm(ValueError):
    """The submission is outside the bounded term grammar."""


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def word(value):
    return type(value) is int and 0 <= value <= WORD_MASK


def grammar():
    return {
        "word_type": "u32", "arithmetic": "modulo 2**32", "encoding": "UTF-8 JSON array",
        "max_bytes": MAX_BYTES, "max_depth": MAX_DEPTH, "max_nodes": MAX_NODES,
        "forms": [[op, *("u32" for _ in range(arity or (op == "const")))]
                  for op, arity, _ in OPERATIONS],
    }


def identities():
    return {
        "evaluator": digest(Path(__file__).read_bytes()),
        "compiler_policy": digest(encode(grammar())),
        "cost_policy": digest(encode({op: cost for op, _, cost in OPERATIONS})),
    }


def compile_term(raw):
    if len(raw) > MAX_BYTES:
        raise InvalidTerm("byte_limit")
    try:
        term = json.loads(raw.decode("utf-8"))
    except (ValueError, RecursionError) as exc:
        raise InvalidTerm("json") from exc

    code = []
    nodes = 0
    cost = 0
    policy = {op: (arity, weight) for op, arity, weight in OPERATIONS}

    def emit(node, depth):
        nonlocal nodes, cost
        nodes += 1
        if depth > MAX_DEPTH or nodes > MAX_NODES:
            raise InvalidTerm("term_limit")
        if type(node) is not list or not node or type(node[0]) is not str or node[0] not in policy:
            raise InvalidTerm("opcode")
        op = node[0]
        arity, weight = policy[op]
        if op == "const":
            if len(node) != 2 or not word(node[1]):
                raise InvalidTerm("constant_type")
            code.append((op, node[1]))
        else:
            if len(node) != arity + 1:
                raise InvalidTerm("arity")
            for operand in node[1:]:
                emit(operand, depth + 1)
            code.append((op, None))
        cost += weight

    emit(term, 1)
    return tuple(code), cost, digest(encode(term))


def execute(code, x, y):
    stack = []
    for op, immediate in code:
        if op == "x":
            stack.append(x)
        elif op == "y":
            stack.append(y)
        elif op == "const":
            stack.append(immediate)
        else:
            right = stack.pop()
            left = stack.pop()
            if op == "add":
                result = left + right
            elif op == "sub":
                result = left - right
            elif op == "xor":
                result = left ^ right
            elif op == "mul":
                result = left * right
            else:
                raise AssertionError("Unknown compiled opcode")
            stack.append(result & WORD_MASK)
    return stack[0]


def expected(task, x, y):
    if task == "identity":
        return x
    if task == "sum":
        return (x + y) % (1 << 32)
    raise ValueError("Unknown task")


def check(task, code, cases, *, disclose_witness=False):
    failures = 0
    first = None
    for x, y in cases:
        want = expected(task, x, y)
        actual = execute(code, x, y)
        if actual != want:
            failures += 1
            if disclose_witness and first is None:
                first = {"input": [x, y], "expected": want, "actual": actual}
    return failures, first

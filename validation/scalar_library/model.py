"""Typed, first-order wrapping u64 terms and prefix byte costs."""

from dataclasses import dataclass
import hashlib
import json

from validation.egglog_candidates.run import BINOPS

WORD = "u64"
SEMANTICS = "wrapping-u64-zero-overshift-v1"
ENCODING = "scalar-prefix-v1"
OPS = tuple(sorted(BINOPS))
MAX_DEPTH = 64
MAX_NODES = 8192
MAX_DEFS = 32
MAX_PARAMS = 8


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def read_json(data):
    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), "Duplicate JSON key")
        return result

    return json.loads(data, object_pairs_hook=unique)


@dataclass(frozen=True)
class Definition:
    parameters: tuple[str, ...]
    result: str
    dependencies: tuple[int, ...]
    body: tuple


def children(term):
    if term[0] == "call":
        return term[2:]
    if term[0] in OPS:
        return term[1:]
    return ()


def dependencies(term):
    calls = {term[1]} if term[0] == "call" else set()
    for child in children(term):
        calls.update(dependencies(child))
    return tuple(sorted(calls))


def validate(term, definitions=(), parameters=None):
    """Require a program or a closed definition body, not a mix of scopes."""
    remaining = MAX_NODES

    def visit(node, depth):
        nonlocal remaining
        remaining -= 1
        require(remaining >= 0 and depth <= MAX_DEPTH, "Term exceeds its size limit")
        require(isinstance(node, tuple) and bool(node) and isinstance(node[0], str),
                "Invalid term")
        tag, *args = node
        if tag in ("input", "param", "const"):
            require(len(args) == 1 and type(args[0]) is int and args[0] >= 0,
                    "Invalid scalar leaf")
            bound = {"input": 2 if parameters is None else 0,
                     "param": 0 if parameters is None else parameters,
                     "const": 1 << 64}[tag]
            require(args[0] < bound, "Scalar leaf is outside its scope or range")
            return
        if tag == "call":
            require(bool(args) and type(args[0]) is int and 0 <= args[0] < len(definitions),
                    "Invalid or nonpreceding definition reference")
            arity = len(definitions[args[0]].parameters)
            args = args[1:]
        else:
            require(tag in OPS, "Unknown scalar operator")
            arity = 2
        require(len(args) == arity, "Wrong scalar arity")
        for arg in args:
            visit(arg, depth + 1)

    visit(term, 0)


def freeze_library(definitions):
    definitions = tuple(definitions)
    require(len(definitions) <= MAX_DEFS, "Too many definitions")
    for index, definition in enumerate(definitions):
        require(isinstance(definition.parameters, tuple) and
                len(definition.parameters) <= MAX_PARAMS and
                all(parameter == WORD for parameter in definition.parameters) and
                definition.result == WORD, "Invalid definition signature")
        validate(definition.body, definitions[:index], len(definition.parameters))
        require(definition.dependencies == dependencies(definition.body),
                "Definition dependency list differs from body")
    return definitions


def expand(term, library, parameters=None):
    """Substitute positional parameters with expanded arguments in a new frame."""
    validate(term, library, parameters)
    remaining = MAX_NODES

    def visit(node, frame, depth):
        nonlocal remaining
        remaining -= 1
        require(remaining >= 0 and depth <= MAX_DEPTH, "Expansion exceeds its size limit")
        tag = node[0]
        if tag == "param":
            return frame[node[1]]
        if tag == "call":
            index = node[1]
            args = tuple(visit(child, frame, depth + 1) for child in node[2:])
            return visit(library[index].body, args, depth + 1)
        if tag in OPS:
            return (tag, *(visit(child, frame, depth + 1) for child in node[1:]))
        return node

    frame = tuple(("param", i) for i in range(parameters or 0))
    result = visit(term, frame, 0)
    # Substitution can duplicate large arguments. Limit the expanded tree too.
    validate(result, parameters=parameters)
    return result


def varint(value):
    result = bytearray()
    while value >= 128:
        result.append((value & 127) | 128)
        value >>= 7
    result.append(value)
    return bytes(result)


def term_bytes(term):
    tag, *args = term
    if tag == "const":
        return b"\x10" + args[0].to_bytes(8, "little")
    if tag in ("input", "param"):
        return bytes([0x11 if tag == "input" else 0x12]) + varint(args[0])
    if tag == "call":
        prefix = b"\x13" + varint(args[0]) + varint(len(args) - 1)
        args = args[1:]
    else:
        prefix = bytes([0x20 + OPS.index(tag)])
    return prefix + b"".join(map(term_bytes, args))


def definition_bytes(index, definition):
    # SL, version, record tag, identity, signature, dependencies, body.
    arity = len(definition.parameters)
    deps = definition.dependencies
    return (b"SL\x01D" + varint(index) + varint(arity) + b"\x01" * (arity + 1) +
            varint(len(deps)) + b"".join(map(varint, deps)) + term_bytes(definition.body))


def program_bytes(term):
    # The shared signature is (u64, u64) -> u64, with type tag 1.
    return b"SL\x01P\x02\x01\x01\x01" + term_bytes(term)


def from_egg(term):
    if term in ("varA", "varB"):
        return ("input", int(term == "varB"))
    if term[0] == "c":
        return ("const", (1 << 64) - 1 if term[1] == "all" else int(term[1]))
    return (term[0], *(from_egg(child) for child in term[1:]))


def to_egg(term):
    if term[0] == "input":
        return ("varA", "varB")[term[1]]
    if term[0] == "const":
        return ("c", str(term[1]))
    return (term[0], *(to_egg(child) for child in term[1:]))


# These directed equations also form Babble's only domain-specific rewrite file.
EQUATIONS = ("mul8-as-shl3", "add-zero")


def equivalents(term):
    """At most one application of a declared equation, in tree order."""
    tag = term[0]
    if tag not in OPS:
        return
    left, right = term[1:]
    if tag == "u64Mul" and right == ("const", 8):
        yield ("u64Shl", left, ("const", 3))
    if tag == "u64Add" and right == ("const", 0):
        yield left
    yield from ((tag, variant, right) for variant in equivalents(left))
    yield from ((tag, left, variant) for variant in equivalents(right))


def match(pattern, node, bindings):
    if pattern[0] == "param":
        return bindings.setdefault(pattern[1], node) == node
    if pattern[0] != node[0]:
        return False
    if pattern[0] not in OPS:
        return pattern == node
    return all(match(p, n, bindings) for p, n in zip(pattern[1:], node[1:]))


def replay(source, library, equation_aware=False):
    """Select the cheapest structural use of the frozen library, with stable ties."""
    templates = tuple(expand(defn.body, library[:i], len(defn.parameters))
                      for i, defn in enumerate(library))

    def factor(term):
        best = (term[0], *(factor(arg) for arg in term[1:])) if term[0] in OPS else term
        variants = (term, *equivalents(term)) if equation_aware and templates else (term,)
        for variant in variants:
            for index, template in enumerate(templates):
                bindings = {}
                arity = len(library[index].parameters)
                if template[0] == "param" or not match(template, variant, bindings) or len(bindings) != arity:
                    continue
                # Keep the equation application inside the replacement call.
                candidate = ("call", index, *(bindings[i] for i in range(arity)))
                if len(term_bytes(candidate)) < len(term_bytes(best)):
                    best = candidate
        return best

    return factor(source)

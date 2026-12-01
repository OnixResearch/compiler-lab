import hashlib
import json
import re

PROFILES = {"add": 2, "reinterpret": 1, "split": 3, "fused": 3}


def encode(value):
    return (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()


def masks(bits):
    n = {32: 23, 64: 52}[bits]
    frac = (1 << n) - 1
    return ((1 << (bits - 1)) - 1) ^ frac, 1 << (n - 1), frac


def word(value, bits):
    return f"{value:0{bits // 4}x}"


def validate(case):
    if not isinstance(case, dict) or set(case) != set(
        "version seed size width opcode policy rows".split()
    ):
        raise ValueError("invalid case fields")
    version, seed, size, bits = (case[k] for k in ("version", "seed", "size", "width"))
    if (any(type(x) is not int for x in (version, seed, size, bits)) or version != 1
            or bits not in (32, 64) or not 0 <= seed < 2**64 or not 1 <= size <= 128):
        raise ValueError("invalid case header")
    policy = case["policy"]
    if type(policy) is not str or policy not in PROFILES or case["opcode"] != opcode(policy):
        raise ValueError("unknown opcode or policy")
    rows = case["rows"]
    if not isinstance(rows, list) or len(rows) != size:
        raise ValueError("invalid row count")
    for row in rows:
        if (not isinstance(row, list) or len(row) != PROFILES[policy]
                or any(not isinstance(w, str) or not re.fullmatch(f"[0-9a-f]{{{bits // 4}}}", w) for w in row)):
            raise ValueError("invalid operand width or arity")
    return case


def opcode(policy):
    return "mul_add" if policy in ("split", "fused") else policy


def boundaries(bits, policy):
    exp, q, frac = masks(bits)
    sign = 1 << (bits - 1)
    n = frac.bit_length()
    one = (exp >> (n + 1)) << n
    normal = frac + 1
    half_ulp = one - ((n + 1) << n)
    if policy == "reinterpret":
        return [(x,) for x in (sign | exp | 1, exp | q | 3, exp | q, 0, sign, 1, frac, normal, one, one + 1, exp - 1, exp, sign | exp)]
    pairs = [(sign, sign), (1, 0), (frac, 1), (normal, sign | frac),
             (one, half_ulp), (one + 1, half_ulp), (one, half_ulp + (1 << n)),
             (exp - 1, exp - 1), (exp, exp), (exp, sign | exp),
             (exp | q, one), (sign | exp | q, one), (exp | q | 3, one),
             (sign | exp | 1, one), (0, sign)]
    if policy == "add":
        return pairs
    return [(one + 1, one - 2, sign | one), (exp, 0, one),
            *((a, one, b) for a, b in pairs)]


def generate(bits, policy, seed, size):
    case = dict(version=1, seed=seed, size=size, width=bits, opcode=opcode(policy), policy=policy, rows=[])
    if bits not in (32, 64) or policy not in PROFILES or not 1 <= size <= 128 or not 0 <= seed < 2**64:
        raise ValueError("invalid generator settings")
    rows = boundaries(bits, policy)[:size]
    for i in range(len(rows), size):
        raw = hashlib.sha256(seed.to_bytes(8, "big") + i.to_bytes(1, "big")).digest()
        step = bits // 8
        rows.append(tuple(int.from_bytes(raw[j:j + step], "big") for j in range(0, PROFILES[policy] * step, step)))
    case["rows"] = [[word(x, bits) for x in row] for row in rows]
    return validate(case)


def wat(case):
    bits, policy = case["width"], case["policy"]
    if policy == "fused":
        raise ValueError("unsupported: scalar Wasm has no strict fused operation")
    i, f = f"i{bits}", f"f{bits}"
    arity = PROFILES[policy]
    body = []
    for arg in range(arity):
        body.extend([f"local.get {arg}", f"{f}.reinterpret_{i}"])
        if arg == 1 and policy == "split":
            body.append(f"{f}.mul")
    if arity > 1:
        body.append(f"{f}.add")
    body.append(f"{i}.reinterpret_{f}")
    return f'(module (func (export "f") (param {" ".join([i] * arity)}) (result {i})\n  ' + '\n  '.join(body) + '\n))\n'


def is_nan(x, exp, frac):
    return x & exp == exp and bool(x & frac)


def predicate(case, backend, operands, reference):
    if backend not in ("native", "cranelift", "winch", "wasmi"):
        raise ValueError("unknown backend contract")
    exp, q, frac = masks(case["width"])
    nan_inputs = [x for x in operands if is_nan(x, exp, frac)]
    nan_result = is_nan(reference, exp, frac)
    kind = "exact"
    if case["policy"] != "reinterpret":
        if backend == "native" and (nan_inputs or nan_result):
            kind = "excluded-native-nan"
        elif nan_result:
            kind = "canonical-nan" if all(x & frac == q for x in nan_inputs) else "arithmetic-nan"
    return dict(id=kind, exponent=exp, quiet=q, fraction=frac)


def classify(p, reference, actual, bits):
    kind = p["id"]
    if kind == "exact":
        if reference == actual:
            return "match"
        sign = 1 << (bits - 1)
        if (reference, actual) == (sign, 0):
            return "lost-zero-sign"
        if (reference, actual) == (0, sign):
            return "changed-zero-sign"
        if 0 < reference & (sign - 1) <= p["fraction"] and actual == reference & sign:
            return "flushed-subnormal"
        return "wrong-bits"
    if kind not in ("canonical-nan", "arithmetic-nan"):
        raise ValueError("unknown scoring predicate")
    fraction = actual & p["fraction"]
    if actual & p["exponent"] == p["exponent"] and fraction & p["quiet"]:
        if kind == "arithmetic-nan" or fraction == p["quiet"]:
            return "match"
    return "outside-nan-set"

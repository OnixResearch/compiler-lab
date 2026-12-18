"""AST plans and fault controls for bounded integer matrix products."""

from copy import deepcopy

from .model import MAX_INTEGER, ModelError, validate_contract

DEFAULT_TILE = {"m": 3, "n": 4, "k": 5}
DEFAULT_BUDGETS = {"scratch_bytes": 4096, "reads_bytes": 1000000, "writes_bytes": 1000000}
VARIANTS = ("naive", "interchanged", "blocked")
CONTROL_NAMES = (
    "ragged-tail", "packing-stride", "duplicate-k", "missing-k", "reset-chunk",
    "overlap-output", "uninitialized-panel", "premature-reuse", "oversized-panels", "understated-traffic",
)


def _add(left, right):
    return ["+", left, right]


def _mul(left, right):
    return ["*", left, right]


def _index(row, stride, column):
    return _add(_mul(row, stride), column)


def _loop(var, start, stop, body, step=1):
    return {"op": "for", "var": var, "start": start, "stop": stop, "step": step, "body": body}


def _set(buffer, index, value=0):
    return {"op": "set", "dst": [buffer, index], "value": value}


def _phase(name, body):
    return {"op": "phase", "name": name, "body": body}


def _padded(elements):
    return ((elements + 15) // 16) * 16


def make_plan(contract, variant, tile=None):
    """Return a complete AST for one supported traversal."""
    validate_contract(contract)
    if type(variant) is not str or variant not in VARIANTS:
        raise ModelError("unsupported", "unknown matrix plan variant")
    tile = dict(DEFAULT_TILE) if tile is None else deepcopy(tile)
    if type(tile) is not dict or set(tile) != {"m", "n", "k"}:
        raise ModelError("invalid", "tile must contain exactly m, n, and k")
    if any(type(value) is not int or not 1 <= value <= MAX_INTEGER for value in tile.values()):
        raise ModelError("invalid", "tile sizes must be positive bounded integers")
    m, n, k = (contract[key] for key in ("m", "n", "k"))
    lda, ldb, ldc = (contract[key] for key in ("lda", "ldb", "ldc"))
    ci = _index("i", ldc, "j")
    ai = _index("i", lda, "k")
    bi = _index("k", ldb, "j")
    mac = {"op": "mac", "dst": ["C", ci], "left": ["A", ai], "right": ["B", bi]}
    if variant == "naive":
        program = [_phase("compute", [_loop("i", 0, m, [_loop("j", 0, n, [
            _set("C", ci), _loop("k", 0, k, [mac]),
        ])])])]
    elif variant == "interchanged":
        initialize = _loop("i", 0, m, [_loop("j", 0, n, [_set("C", ci)])])
        accumulate = _loop("i", 0, m, [_loop("k", 0, k, [_loop("j", 0, n, [mac])])])
        program = [_phase("compute", [initialize, accumulate])]
    else:
        tm, tn, tk = (tile[key] for key in ("m", "n", "k"))
        stride = ((n + tn - 1) // tn) * tn
        panel_elements = _padded(k * stride)
        tile_elements = _padded(tm * tn)
        if max(panel_elements, tile_elements, stride) > MAX_INTEGER:
            raise ModelError("resource_refused", "tile storage exceeds the integer bound")
        pi = _index("k", stride, "j")
        ti = _index(["-", "i", "i0"], tn, ["-", "j", "j0"])
        pack = _phase("pack", [
            _loop("p", 0, panel_elements, [_set("P", "p")]),
            _loop("k", 0, k, [_loop("j", 0, n, [_set("P", pi, ["B", bi])])]),
        ])
        i_end = ["min", m, _add("i0", tm)]
        j_end = ["min", n, _add("j0", tn)]
        k_end = ["min", k, _add("k0", tk)]
        tile_mac = {"op": "mac", "dst": ["T", ti], "left": ["A", ai], "right": ["P", pi]}
        chunks = _loop("k0", 0, k, [
            _loop("i", "i0", i_end, [
                _loop("j", "j0", j_end, [_loop("k", "k0", k_end, [tile_mac])]),
            ]),
        ], step=tk)
        output = _loop("i", "i0", deepcopy(i_end), [
            _loop("j", "j0", deepcopy(j_end), [_set("C", ci, ["T", deepcopy(ti)])]),
        ])
        compute = _phase("compute", [_loop("i0", 0, m, [_loop("j0", 0, n, [
            _loop("t", 0, tile_elements, [_set("T", "t")]), chunks, output,
        ], step=tn)], step=tm)])
        program = [
            {"op": "alloc", "buffer": "P", "elements": panel_elements, "alignment": 64},
            {"op": "alloc", "buffer": "T", "elements": tile_elements, "alignment": 64},
            pack, compute, {"op": "free", "buffer": "T"}, {"op": "free", "buffer": "P"},
        ]
    return {"schema": 1, "name": variant, "tile": tile,
            "budgets": dict(DEFAULT_BUDGETS), "program": program}


def _nodes(body):
    for node in body:
        yield node
        if "body" in node:
            yield from _nodes(node["body"])


def _find(plan, op, **fields):
    return next(node for node in _nodes(plan["program"])
                if node["op"] == op and all(node.get(key) == value for key, value in fields.items()))


def controls(contract):
    """Return ten actual AST mutations of the blocked plan."""
    base = make_plan(contract, "blocked")
    result = {}
    for name in CONTROL_NAMES:
        plan = deepcopy(base)
        plan["name"] = name
        compute = _find(plan, "phase", name="compute")
        pack = _find(plan, "phase", name="pack")
        if name == "ragged-tail":
            loop = _find(plan, "for", var="i")
            loop["stop"] = _add("i0", plan["tile"]["m"])
        elif name == "packing-stride":
            copy = _find(plan, "set", dst=["P", _index("k", ((contract["n"] + 3) // 4) * 4, "j")])
            copy["dst"][1] = _index("k", ((contract["n"] + 3) // 4) * 4 - 1, "j")
        elif name == "duplicate-k":
            loop = _find(plan, "for", var="k0")
            mac_loop = next(node for node in _nodes(loop["body"]) if node["op"] == "for" and node["var"] == "k")
            mac_loop["body"].append(deepcopy(mac_loop["body"][0]))
        elif name == "missing-k":
            loop = next(node for node in _nodes(compute["body"]) if node["op"] == "for" and node["var"] == "k")
            loop["stop"] = ["min", contract["k"] - 1, _add("k0", plan["tile"]["k"])]
        elif name == "reset-chunk":
            outer = next(node for node in _nodes(compute["body"]) if node["op"] == "for" and node["var"] == "j0")
            initialize = outer["body"].pop(0)
            chunks = outer["body"][0]
            chunks["body"].insert(0, initialize)
        elif name == "overlap-output":
            loop = _find(plan, "for", var="j0")
            loop["step"] = plan["tile"]["n"] - 1
        elif name == "uninitialized-panel":
            pack["body"].pop(0)
            loop = next(node for node in _nodes(pack["body"]) if node["op"] == "for" and node["var"] == "j")
            loop["stop"] = contract["n"] - 1
        elif name == "premature-reuse":
            release = plan["program"].pop()
            plan["program"].insert(3, release)
        elif name == "oversized-panels":
            _find(plan, "alloc", buffer="P")["elements"] = _padded(plan["budgets"]["scratch_bytes"] // 4 + 1)
        elif name == "understated-traffic":
            pack["body"].append(deepcopy(pack["body"][-1]))
            plan["budgets"]["reads_bytes"] = 0
        result[name] = plan
    return result

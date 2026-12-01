"""Guard a local Case substitution before it can change the term."""

from . import value


class Unclassified(ValueError):
    pass


def signature(term):
    """Derive a type, a value graph, and an ordered trace from one term."""
    if not isinstance(term, dict) or set(term) - {"schema", "steps", "buffers", "return"}:
        raise Unclassified("Unknown term fields.")
    schema = term.get("schema")
    if type(schema) is not int or schema not in (1, 2):
        raise Unclassified("Unknown Case schema.")
    steps = term.get("steps")
    if not isinstance(steps, list) or len(steps) > 256:
        raise Unclassified("Expected at most 256 Case steps.")

    ports = {"x": "u64", "y": "u64"}
    if "buffers" in term:
        buffers = term["buffers"]
        if not isinstance(buffers, dict) or set(buffers) != {"input", "output_len"}:
            raise Unclassified("Unknown buffer layout.")
        words, length = buffers["input"], buffers["output_len"]
        if (not isinstance(words, list) or len(words) > 16 or not all(map(is_word, words))
                or type(length) is not int or not 0 <= length <= 16):
            raise Unclassified("Expected bounded u64 buffers.")
        ports.update(input={"type": "u64", "length": len(words), "access": "read"},
                     output={"type": "u64", "length": length, "access": "write"})

    nodes = {}

    def node(op, *args, ty="u64", depends=(), **fields):
        # Content keys keep operand identities stable across unrelated step deletions.
        dependencies = {item for arg in args for item in nodes[arg]["depends_on"]}
        entry = {"op": op, "type": ty, "args": list(args),
                 "depends_on": sorted(dependencies.union(depends)), **fields}
        key = value.digest(entry)
        nodes[key] = entry
        return key

    first = acc = node("input", name="x", depends=("x",))
    y = node("input", name="y", depends=("y",))
    checksum = node("word", value=0) if schema == 2 else None
    states = [acc]
    trace = []
    for position, step in enumerate(steps):
        if not isinstance(step, dict):
            raise Unclassified(f"Step {position} is not an operation.")
        kind = step.get("kind")
        if kind == "scalar":
            if (set(step) - {"kind", "op", "immediate", "operand", "wide"}
                    or step.get("op") != "xor" or not is_word(step.get("immediate"))
                    or step.get("wide", False) is not False):
                raise Unclassified(f"Unknown scalar step at {position}.")
            immediate = step["immediate"]
            operand = step.get("operand", "mixed")
            if operand == "mixed":
                rhs = node("xor", y, node("word", value=immediate))
            elif schema == 2 and operand == "constant":
                rhs = node("word", value=immediate)
            elif schema == 2 and operand == "input":
                rhs = y
            elif schema == 2 and operand == "first":
                rhs = first
            else:
                raise Unclassified(f"Unknown scalar operand at {position}.")
            acc = node("xor", acc, rhs)
        elif kind in ("load", "store"):
            region = "input" if kind == "load" else "output"
            index = step.get("index")
            if (set(step) != {"kind", "index"} or region not in ports
                    or type(index) is not int or not 0 <= index < ports[region]["length"]):
                raise Unclassified(f"Unclassified {kind} at step {position}.")
            if kind == "load":
                acc = node("read", region=region, index=index, depends=(f"input[{index}]",))
            trace.append({"kind": kind, "region": region, "index": index, "value": acc})
        else:
            raise Unclassified(f"Unknown operation at step {position}.")
        states.append(acc)
        if schema == 2:
            previous = checksum
            checksum = node("xor", node("rotl", previous, bits=7), acc)
            trace.append({"kind": "checksum", "previous": previous,
                          "accumulator": acc, "value": checksum})

    observed = checksum if schema == 2 else acc
    result = node("xor", observed, node("rotl", y, bits=17))
    projection = term.get("return")
    if projection == ["low32", "acc"]:
        result = node("low32", result, ty="u32")
    elif projection != "acc":
        raise Unclassified("Unknown result operation.")
    return {"inputs": ports, "output": nodes[result]["type"], "result": result,
            "observation": "checksum" if schema == 2 else "final-word",
            "effects": trace, "pure": not trace, "values": nodes, "accumulators": states}


def is_word(value):
    return type(value) is int and 0 <= value <= (1 << 64) - 1


def substitute(request, original):
    """Match typed (x XOR v) XOR v and replace those two steps with x."""
    before, after, at = request["original"], request["candidate"], request["at"]
    steps = before["steps"]
    if at + 2 > len(steps) or after["steps"] != steps[:at] + steps[at + 2:]:
        return None
    x, inner, outer = original["accumulators"][at:at + 3]
    nodes = original["values"]
    if any(nodes[key]["type"] != "u64" for key in (x, inner, outer)):
        return None
    if nodes[inner]["op"] != "xor" or nodes[outer]["op"] != "xor":
        return None
    left, v = nodes[inner]["args"]
    if left != x or nodes[outer]["args"] != [inner, v] or nodes[v]["type"] != "u64":
        return None
    return {"at": at, "lhs": outer, "rhs": x, "type": "u64", "bindings": {"x": x, "v": v}}


def validate_request(request):
    if not isinstance(request, dict) or set(request) != {"rule", "at", "inputs", "original", "candidate"}:
        raise ValueError("Expected rule, at, inputs, original, and candidate fields.")
    if type(request["at"]) is not int or not 0 <= request["at"] <= 256:
        raise ValueError("Expected a bounded rule position.")
    inputs = request["inputs"]
    if (not isinstance(inputs, list) or not 1 <= len(inputs) <= 128
            or any(not isinstance(row, list) or len(row) != 2 or not all(map(is_word, row))
                   for row in inputs)):
        raise ValueError("Expected 1 to 128 pairs of u64 replay inputs.")


def inspect(request):
    """Check one exact pair. A value-checked pair still requires Case replay."""
    validate_request(request)
    record = {"schema": 1, "request": request, "binding": value.digest(request),
              "signatures": {}, "substitution": None, "value_check": None}

    def decide(decision, reason):
        return {**record, "decision": decision, "reason": reason}

    for side in ("original", "candidate"):
        try:
            record["signatures"][side] = signature(request[side])
        except Unclassified as error:
            record["signatures"][side] = {"unknown": str(error)}
    original, candidate = (record["signatures"][side] for side in ("original", "candidate"))
    if "unknown" in original or "unknown" in candidate:
        return decide("refuted", "unknown_signature")
    if any(original[key] != candidate[key] for key in ("inputs", "output")):
        return decide("refuted", "type_changed")
    if original["observation"] != candidate["observation"]:
        return decide("refuted", "observation_changed")
    def memory(sig):
        return [effect for effect in sig["effects"] if effect["kind"] != "checksum"]

    if memory(original) != memory(candidate):
        return decide("refuted", "memory_effect_changed")
    if original["effects"] != candidate["effects"]:
        return decide("refuted", "observation_changed")
    if (request["rule"] != value.RULE or original["output"] != "u64"
            or original["observation"] != "final-word" or not original["pure"]
            or "buffers" in request["original"]):
        return decide("unsupported", "outside_pure_xor_profile")
    record["substitution"] = substitute(request, original)
    if record["substitution"] is None:
        return decide("refuted", "rule_does_not_match")
    try:
        evidence = value.check(request)
    except ValueError:
        return decide("unsupported", "no_value_check")
    record["value_check"] = evidence
    if evidence["binding"] != record["binding"] or not evidence["equal"]:
        return decide("refuted", "value_check_failed")
    return decide("value_checked", "pure_xor_cancellation")

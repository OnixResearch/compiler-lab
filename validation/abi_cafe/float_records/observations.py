"""Check ABI Cafe callback bytes against the profile words."""

import json


SIDES = ("caller", "callee")


def _unique_object(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON key {key!r}")
        obj[key] = value
    return obj


def _incomplete(detail):
    return {"status": "incomplete", "detail": detail}


def compare_trace(text, manifest):
    """Compare all fields only after the callback trace is complete."""
    expected = []
    for function in manifest["functions"]:
        call = manifest["calls"][function]
        names = manifest["layouts"][call["record"]]["fields"]
        expected.append([(function, role, name, word)
                         for role in ("argument", "return")
                         for name, word in zip(names, call[role], strict=True)])

    current = {}
    selected = set()
    observed = {}
    done = False
    if not isinstance(text, str):
        return _incomplete("expected trace text")
    for line_no, line in enumerate(text.removesuffix("\n").split("\n"), 1):
        if done:
            return _incomplete(f"line {line_no}: data after done")
        try:
            event = json.loads(line, object_pairs_hook=_unique_object)
        except (ValueError, RecursionError) as exc:
            return _incomplete(f"line {line_no}: invalid JSON: {exc}")
        if event == {"info": "done"}:
            done = True
            continue
        if not isinstance(event, dict) or event.get("id") not in SIDES:
            return _incomplete(f"line {line_no}: expected a caller or callee event")
        side = event["id"]
        if event.get("info") == "func" and event.keys() == {"info", "id", "func"}:
            func = event["func"]
            if type(func) is not int or not 0 <= func < len(expected):
                return _incomplete(f"line {line_no}: invalid {side} function index")
            if (side, func) in selected:
                return _incomplete(f"line {line_no}: duplicate {side} function {func}")
            current[side] = func
            selected.add((side, func))
        elif event.get("info") == "val" and event.keys() == {"info", "id", "val", "bytes"}:
            if side not in current:
                return _incomplete(f"line {line_no}: {side} value before function")
            func = current[side]
            idx = event["val"]
            if type(idx) is not int or not 0 <= idx < len(expected[func]):
                return _incomplete(f"line {line_no}: invalid {side} value index")
            key = (side, func, idx)
            if key in observed:
                return _incomplete(f"line {line_no}: duplicate {side} function {func} value {idx}")
            raw = event["bytes"]
            if (not isinstance(raw, list) or len(raw) != 4
                    or any(type(b) is not int or not 0 <= b <= 255 for b in raw)):
                return _incomplete(f"line {line_no}: expected four bytes")
            observed[key] = bytes(reversed(raw)).hex()
        else:
            return _incomplete(f"line {line_no}: unexpected event")

    if not done:
        return _incomplete("missing done event")
    fields = []
    mismatches = []
    for func, rows in enumerate(expected):
        for idx, (function, role, name, word) in enumerate(rows):
            field = {"function": function, "role": role, "field": name, "expected": word}
            row = field.copy()
            for side in SIDES:
                key = (side, func, idx)
                if key not in observed:
                    return _incomplete(f"missing {side} {function} {role} {name}")
                row[side] = observed[key]
                if row[side] != word:
                    mismatches.append({**field, "side": side, "observed": row[side]})
            fields.append(row)
    return {"status": "value-error" if mismatches else "pass", "fields": fields,
            "mismatches": mismatches}

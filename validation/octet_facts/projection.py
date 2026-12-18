"""Bounded mappings for Lab SMIR v1 and audited Octet Architecture IR v2."""

import re

LAB_MAPPING = "lab-smir-v1/fixture-v1"
OCTET_MAPPING = "octet-architecture-shard-v2/fixture-v1"
PLAIN_PATH = re.compile(r"fixture(?:::[A-Za-z_][A-Za-z_0-9]*)+")
LEGACY_SPAN = re.compile(r"([1-9][0-9]*):([1-9][0-9]*)")
RANGE_SPAN = re.compile(r"([1-9][0-9]*):([1-9][0-9]*): ([1-9][0-9]*):([1-9][0-9]*)")


def span_point(value, source_name):
    """Read a 1-based terminator point from a two-ended or single span."""
    prefix = source_name + ":"
    if value.startswith(prefix):
        value = value[len(prefix):].lstrip()
    ranged = RANGE_SPAN.fullmatch(value)
    if ranged is not None:
        return [int(ranged[3]), int(ranged[4])]
    point = LEGACY_SPAN.fullmatch(value)
    if point is not None:
        return [int(point[1]), int(point[2])]
    return None


class EvidenceError(ValueError):
    pass


def require(condition, detail):
    if not condition:
        raise EvidenceError(detail)


def index(rows, field):
    require(isinstance(rows, list), f"{field} records must be an array")
    result = {}
    for row in rows:
        key = row[field]
        require(isinstance(key, str) and key and key not in result, f"invalid or duplicate {field}: {key}")
        result[key] = row
    return result


def lab(record, inventory, options, source_name="fixture.rs"):
    require(type(record["schema"]) is int and record["schema"] == 1, "unsupported Lab record schema")
    require(record["crate"] == inventory["crate"], "unexpected Lab crate")
    require(record["options"] == options, "unexpected Lab compiler options")
    require("core" in record["crates"].split(","), "missing Lab sysroot crate inventory")
    items = index(record["items"], "name")
    instances = index(record["instances"], "definition")
    require(instances.keys() <= items.keys(), "instance has no definition in this record")
    values, states = {}, {}
    supplemental = {"opaque_calls": [], "unsupported_spans": []}
    for path, item in items.items():
        if not PLAIN_PATH.fullmatch(path):
            continue
        if item.get("body") == "none":
            states[f"definition:{path}"] = "opaque"
            continue
        require(item["blocks"].isdecimal() and int(item["blocks"]) > 0, f"invalid definition body: {path}")
        values[f"definition:{path}"] = True
        # A deduplicated target list cannot prove one-to-one call coverage.
        # Only a named target can establish an opaque identity here.
        for target in filter(None, item["calls"].split(",")):
            if PLAIN_PATH.fullmatch(target) and target in items and items[target].get("body") != "none":
                values[f"direct-call:{path}->{target}"] = True
            else:
                supplemental["opaque_calls"].append([path, target])
                key = f"direct-call:{path}->{target}"
                if key in inventory["facts"]:
                    states[key] = "opaque"
        spans = []
        for span in filter(None, item["spans"].split(";")):
            point = span_point(span, source_name)
            if point is None:
                supplemental["unsupported_spans"].append([path, span])
                states[f"mir-terminator-spans:{path}"] = "unsupported"
            else:
                spans.append(point)
        key = f"mir-terminator-spans:{path}"
        if spans and key not in states:
            values[key] = sorted(spans)
    # This is a property of the SHA-256-pinned extractor source, not an inferred
    # type argument from the definition name or a generic call display string.
    wrap = instances.get("fixture::wrap")
    if wrap is not None:
        require(wrap["blocks"].isdecimal() and wrap["locals"].isdecimal(), "invalid instance body counts")
        key = "instance:fixture::wrap::<u32>"
        if int(wrap["blocks"]) > 0 and int(wrap["locals"]) > 0 and "definition:fixture::wrap" in values:
            values[key] = True
        else:
            states[key] = "opaque"
    return values, states, supplemental


def octet(shard, source):
    """Map supported facts inside one already bound native unit."""
    facts = index(shard["facts"], "fact_id")
    spans = index(shard["spans"], "span_id")
    items = index([fact for fact in facts.values() if fact["kind"] == "item"], "item_id")
    unknowns = index(shard["unknowns"], "unknown_id")
    values, states = {}, {}
    supplemental = {"hir_static_references": {}, "definition_spans": {}, "unsupported_spans": [],
                    "unknowns": sorted(unknowns)}

    def authored_span(span_id):
        span = spans[span_id]
        if span["origin"] != {"kind": "workspace", "source_path": "fixture.rs"} or span["from_expansion"] is not False:
            supplemental["unsupported_spans"].append(span_id)
            return None
        start, end = span["byte_start"], span["byte_end"]
        require(type(start) is int and type(end) is int and 0 <= start <= end <= len(source), "invalid Octet span bytes")
        prefix = source[:start]
        line = prefix.count(b"\n") + 1
        column = len(prefix.rsplit(b"\n", 1)[-1].decode())
        require((line, column) == (span["line_start"], span["column_start"]), "invalid Octet span position")
        return [line, column + 1]

    for item in items.values():
        path = item["qualified_path"]
        if item["item_kind"] == "function" and item["origin_crate"] == "fixture" and PLAIN_PATH.fullmatch(path):
            key = f"definition:{path}"
            require(key not in values and key not in states, f"ambiguous Octet definition: {path}")
            point = authored_span(item["span_id"])
            if point is None:
                states[key] = "opaque"
            else:
                values[key] = True
                supplemental["definition_spans"][path] = point
    for fact in facts.values():
        if fact["kind"] != "call":
            continue
        caller = items[fact["caller_item_id"]]["qualified_path"]
        callee = fact["resolved_definition"]
        callee_id = fact["callee_item_id"]
        if fact["dispatch"] != "static" or callee_id is None:
            continue
        require(items[callee_id]["qualified_path"] == callee, "Octet callee identity and qualified path differ")
        if all(f"definition:{path}" in values for path in (caller, callee)):
            point = authored_span(fact["span_id"])
            if point is not None:
                key = f"{caller}->{callee}"
                supplemental["hir_static_references"].setdefault(key, []).append(point)
    for points in supplemental["hir_static_references"].values():
        points.sort()
    return values, states, supplemental

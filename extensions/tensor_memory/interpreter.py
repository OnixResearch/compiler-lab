"""Execute finite tensor plans with physical byte slots and captured handles."""

from .profile import Budget, PROFILE, fields, identifier, identity, integer, require


_EVENT_FIELDS = {
    "bind": {"owner", "slot"},
    "start": {"node"},
    "finish": {"node"},
    "signal": {"event"},
    "wait": {"event"},
    "invalidate": {"owner"},
    "reset": set(),
    "observe": {"views"},
}
_OPERATIONS = {"copy": 1, "scale": 1, "add_const": 1, "add": 2}


def _array(value, label, maximum, budget, minimum=0, limit_outcome="exhausted"):
    require(type(value) is list, f"The {label} must be an array.")
    require(len(value) >= minimum, f"The {label} count must be at least {minimum}.")
    require(len(value) <= maximum, f"The {label} count exceeds the profile bounds.", limit_outcome)
    budget.tick(len(value) + 1, stage="execution")
    return value


def _insert(table, item, label):
    name = identifier(item["id"], label)
    require(name not in table, f"The {label} identity must be unique.")
    table[name] = item


def _cells(value, label, budget, minimum=1):
    require(type(value) is int and value >= minimum, f"The {label} must be an integer of at least {minimum}.")
    require(value <= budget.limits["max_cells"], f"The {label} exceeds the cell budget.", "exhausted")
    return value


def _prepare(graph, plan, row, budget):
    """Check physical input structure without lifetime or schedule analysis."""
    limits = budget.limits
    fields(graph, {"schema", "profile", "owners", "views", "nodes", "input_domain",
                   "outputs", "allocation_dependencies"}, "graph")
    fields(plan, {"schema", "profile", "graph_sha256", "slots", "streams",
                  "happens_before", "events"}, "plan")
    for value in (graph, plan):
        require(type(value["schema"]) is int and value["schema"] == 1,
                "The schema must equal integer one.")
        require(value["profile"] == PROFILE, "The profile identity differs.")
    owners, views, nodes, slots = {}, {}, {}, {}
    total = 0
    for owner in _array(graph["owners"], "owners", limits["max_owners"], budget, 1):
        fields(owner, {"id", "cells", "input"}, "owner")
        _insert(owners, owner, "owner")
        total += _cells(owner["cells"], "owner cells", budget)
        require(type(owner["input"]) is bool, "The owner input flag must be Boolean.")
    require(total <= limits["max_cells"], "The total owner cells exceed the profile bounds.", "exhausted")
    for view in _array(graph["views"], "views", limits["max_views"], budget, 1):
        fields(view, {"id", "owner", "offset", "cells"}, "view")
        _insert(views, view, "view")
        identifier(view["owner"], "view owner")
        require(view["owner"] in owners, "The view owner does not exist.")
        _cells(view["offset"], "view offset", budget, 0)
        _cells(view["cells"], "view cells", budget)
        require(view["offset"] + view["cells"] <= owners[view["owner"]]["cells"],
                "The view exceeds its owner.")
    for node in _array(graph["nodes"], "nodes", limits["max_nodes"], budget):
        fields(node, {"id", "op", "inputs", "output", "argument"}, "node")
        _insert(nodes, node, "node")
        require(type(node["op"]) is str and node["op"] in _OPERATIONS,
                "The node operation is not supported.", "unsupported")
        inputs = _array(node["inputs"], "node inputs", 2, budget, 1, limit_outcome="invalid")
        require(len(inputs) == _OPERATIONS[node["op"]], "The node input count differs.")
        for name in inputs + [node["output"]]:
            identifier(name, "node view")
            require(name in views, "The node view does not exist.")
        length = views[node["output"]]["cells"]
        require(all(views[name]["cells"] == length for name in inputs),
                "The node view lengths differ.")
        integer(node["argument"], "node argument")
        require(node["op"] not in {"copy", "add"} or node["argument"] == 0,
                "The node operation requires argument zero.")
    domain = _array(graph["input_domain"], "input domain", 256, budget, 1, limit_outcome="invalid")
    for value in domain:
        integer(value, "input domain byte")
    require(len(set(domain)) == len(domain), "The input domain must be unique.")
    outputs = _array(graph["outputs"], "graph outputs", limits["max_views"], budget, 1)
    for name in outputs:
        identifier(name, "output view")
        require(name in views, "The output view does not exist.")
    require(len(set(outputs)) == len(outputs), "The output views must be unique.")
    dependencies = _array(graph["allocation_dependencies"], "allocation dependencies",
                          limits["max_owners"] * limits["max_nodes"], budget)
    for dependency in dependencies:
        fields(dependency, {"owner", "until"}, "allocation dependency")
        identifier(dependency["owner"], "dependency owner")
        identifier(dependency["until"], "dependency node")
        require(dependency["owner"] in owners and dependency["until"] in nodes,
                "The allocation dependency identity does not exist.")
    total = 0
    for slot in _array(plan["slots"], "slots", limits["max_cells"], budget, 1):
        fields(slot, {"id", "cells"}, "slot")
        _insert(slots, slot, "slot")
        total += _cells(slot["cells"], "slot cells", budget)
    require(total <= limits["max_cells"], "The total slot cells exceed the profile bounds.", "exhausted")
    streams = _array(plan["streams"], "streams", limits["max_events"], budget, 1)
    for stream in streams:
        identifier(stream, "stream")
    require(len(set(streams)) == len(streams), "The streams must be unique.")
    events = {}
    for event in _array(plan["events"], "events", limits["max_events"], budget):
        require(type(event) is dict and type(event.get("op")) is str,
                "The event must declare an operation.")
        require(event["op"] in _EVENT_FIELDS, "The event operation is not supported.", "unsupported")
        fields(event, {"id", "op", "stream"} | _EVENT_FIELDS[event["op"]], "event")
        _insert(events, event, "event")
        identifier(event["stream"], "event stream")
        require(event["stream"] in streams, "The event stream does not exist.")
        for key, table in (("owner", owners), ("slot", slots), ("node", nodes)):
            if key in event:
                identifier(event[key], f"event {key}")
                require(event[key] in table, f"The event {key} does not exist.")
        if event["op"] == "bind":
            require(owners[event["owner"]]["cells"] <= slots[event["slot"]]["cells"],
                    "The owner exceeds its physical slot.")
        if "event" in event:
            identifier(event["event"], "stream marker")
        if event["op"] == "observe":
            names = _array(event["views"], "observation views", limits["max_views"], budget, 1)
            for name in names:
                identifier(name, "observation view")
                require(name in views, "The observation view does not exist.")
            require(len(set(names)) == len(names), "The observation views must be unique.")
    edges = _array(plan["happens_before"], "explicit dependencies",
                   limits["max_events"] * limits["max_events"], budget)
    for edge in edges:
        _array(edge, "dependency edge", 2, budget, 2, limit_outcome="invalid")
        for name in edge:
            identifier(name, "dependency event")
            require(name in events, "The dependency event does not exist.")
    graph_digest = identity(graph)
    require(plan["graph_sha256"] == graph_digest, "The plan graph identity differs.")
    _array(row, "input row", limits["max_cells"], budget)
    expected = sum(owner["cells"] for owner in owners.values() if owner["input"])
    require(len(row) == expected, "The input row length differs.")
    for value in row:
        integer(value, "input byte")
        require(value in domain, "The input byte is outside the declared domain.")
    return owners, views, nodes, slots, graph_digest


def _access(view, handle, slots, budget):
    slot_name, epoch = handle
    slot = slots[slot_name]
    offset = view["offset"]
    budget.tick(view["cells"], stage="execution")
    return {
        "view": view["id"], "owner": view["owner"], "slot": slot_name,
        "epoch": epoch, "slot_epoch": slot["epoch"], "slot_owner": slot["owner"],
        "offset": offset, "values": list(slot["data"][offset:offset + view["cells"]]),
    }


def execute(graph, plan, row, budget=None):
    """Return physical evidence, not a lifetime or output-correctness verdict."""
    budget = Budget() if budget is None else budget
    owners, views, nodes, declarations, graph_digest = _prepare(graph, plan, row, budget)
    slots = {
        name: {"id": name, "owner": None, "epoch": 0, "data": bytearray(slot["cells"])}
        for name, slot in declarations.items()
    }
    budget.tick(sum(len(slot["data"]) for slot in slots.values()), stage="execution")
    inputs = {}
    offset = 0
    for name, owner in owners.items():
        if owner["input"]:
            inputs[name] = bytes(row[offset:offset + owner["cells"]])
            offset += owner["cells"]
    handles, pending, outputs = {}, {}, {}
    signals = set()
    trace = {
        "schema": 1, "profile": PROFILE, "graph_sha256": graph_digest,
        "plan_sha256": identity(plan), "input": list(row), "steps": [],
        "outputs": outputs, "complete": True,
    }
    for event in plan["events"]:
        budget.tick(stage="execution")
        reads, writes, fault = [], [], None
        operation = event["op"]
        if operation == "bind":
            name, slot_name = event["owner"], event["slot"]
            slot = slots[slot_name]
            slot["epoch"] += 1
            slot["owner"] = name
            budget.tick(len(slot["data"]), stage="execution")
            slot["data"][:] = bytes(len(slot["data"]))
            if owners[name]["input"]:
                slot["data"][:owners[name]["cells"]] = inputs[name]
            handles[name] = (slot_name, slot["epoch"])
        elif operation == "start":
            node = nodes[event["node"]]
            leases = []
            for view_name in node["inputs"] + [node["output"]]:
                budget.tick(stage="execution")
                owner = views[view_name]["owner"]
                if owner not in handles:
                    fault = {"kind": "unbound_owner", "identity": owner}
                    break
                leases.append((view_name, handles[owner]))
            if fault is None:
                pending[node["id"]] = (leases[:-1], leases[-1])
        elif operation == "finish":
            name = event["node"]
            if name not in pending:
                fault = {"kind": "missing_task", "identity": name}
            else:
                node = nodes[name]
                input_leases, output_lease = pending[name]
                for view_name, handle in input_leases:
                    reads.append(_access(views[view_name], handle, slots, budget))
                values = bytearray(reads[0]["values"])
                budget.tick(len(values), stage="execution")
                if node["op"] == "scale":
                    for index in range(len(values)):
                        values[index] = (values[index] * node["argument"]) & 255
                elif node["op"] == "add_const":
                    for index in range(len(values)):
                        values[index] = (values[index] + node["argument"]) & 255
                elif node["op"] == "add":
                    for index in range(len(values)):
                        values[index] = (values[index] + reads[1]["values"][index]) & 255
                view_name, handle = output_lease
                view = views[view_name]
                slots[handle[0]]["data"][view["offset"]:view["offset"] + view["cells"]] = values
                writes.append(_access(view, handle, slots, budget))
                del pending[name]
        elif operation == "signal":
            signals.add(event["event"])
        elif operation == "wait":
            if event["event"] not in signals:
                fault = {"kind": "unsignaled_event", "identity": event["event"]}
        elif operation == "invalidate":
            name = event["owner"]
            if name not in handles:
                fault = {"kind": "unbound_owner", "identity": name}
            else:
                slot = slots[handles[name][0]]
                slot["epoch"] += 1
                slot["owner"] = None
        elif operation == "reset":
            for slot in slots.values():
                budget.tick(stage="execution")
                slot["epoch"] += 1
                slot["owner"] = None
        elif operation == "observe":
            for view_name in event["views"]:
                view = views[view_name]
                owner = view["owner"]
                if owner not in handles:
                    fault = {"kind": "unbound_owner", "identity": owner}
                    break
                access = _access(view, handles[owner], slots, budget)
                reads.append(access)
                outputs[view_name] = list(access["values"])
        snapshots = []
        for slot in slots.values():
            budget.tick(len(slot["data"]), stage="execution")
            snapshots.append({"id": slot["id"], "owner": slot["owner"],
                              "epoch": slot["epoch"], "data": list(slot["data"])})
        step = {"event": event["id"], "reads": reads, "writes": writes,
                "slots": snapshots, "pending": sorted(pending),
                "signals": sorted(signals), "fault": fault}
        budget.retain(step, stage="execution")
        trace["steps"].append(step)
        if fault is not None:
            trace["complete"] = False
            break
    return trace

"""Check the finite tensor graph and each retained physical execution independently."""

import itertools

from .profile import Budget, PROFILE, Problem, canonical, fields, identifier, identity, integer, require


GRAPH_FIELDS = ("schema", "profile", "owners", "views", "nodes", "input_domain", "outputs", "allocation_dependencies")
PLAN_FIELDS = ("schema", "profile", "graph_sha256", "slots", "streams", "happens_before", "events")
EVENT_FIELDS = {
    "bind": ("owner", "slot"), "start": ("node",), "finish": ("node",),
    "signal": ("event",), "wait": ("event",), "invalidate": ("owner",),
    "reset": (), "observe": ("views",),
}


def _list(value, label, budget, limit=None, nonempty=False):
    require(type(value) is list, f"The {label} must be an array.")
    require(not nonempty or bool(value), f"The {label} must not be empty.")
    if limit is not None:
        require(len(value) <= budget.limits[limit], f"The {label} exceed {limit}.", "exhausted")
    budget.tick(len(value) + 1, stage="admission")
    return value


def _unique_ids(values, label):
    seen = set()
    for value in values:
        identifier(value, label)
        require(value not in seen, f"The {label} identities must be unique.")
        seen.add(value)
    return seen


def _version(value):
    require(type(value["schema"]) is int and value["schema"] == 1,
            "The schema must equal integer one.")
    require(value["profile"] == PROFILE, "The profile is not supported.", "unsupported")


def _cells(value, label, budget):
    require(type(value) is int and value > 0, f"The {label} must be a positive integer.")
    require(value <= budget.limits["max_cells"], "The cell budget is exhausted.", "exhausted")
    return value


def _graph(graph, budget):
    fields(graph, GRAPH_FIELDS, "graph")
    _version(graph)
    owner_list = _list(graph["owners"], "owners", budget, "max_owners", True)
    view_list = _list(graph["views"], "views", budget, "max_views", True)
    node_list = _list(graph["nodes"], "nodes", budget, "max_nodes")
    owners, views, nodes = {}, {}, {}
    cells = 0
    for owner in owner_list:
        fields(owner, ("id", "cells", "input"), "owner")
        key = identifier(owner["id"], "owner")
        require(key not in owners, "The owner identities must be unique.")
        cells += _cells(owner["cells"], "owner cells", budget)
        require(type(owner["input"]) is bool, "The input flag must be boolean.")
        owners[key] = owner
    require(cells <= budget.limits["max_cells"], "The owner cell budget is exhausted.", "exhausted")
    for view in view_list:
        fields(view, ("id", "owner", "offset", "cells"), "view")
        key = identifier(view["id"], "view")
        require(key not in views, "The view identities must be unique.")
        owner = identifier(view["owner"], "view owner")
        require(owner in owners, "A view names an unknown owner.")
        _cells(view["cells"], "view cells", budget)
        integer(view["offset"], "view offset", 0, budget.limits["max_cells"])
        require(view["offset"] + view["cells"] <= owners[owner]["cells"],
                "A view exceeds its owner.")
        views[key] = view
    producers = {}
    consumers = {key: [] for key in owners}
    for node in node_list:
        fields(node, ("id", "op", "inputs", "output", "argument"), "node")
        key = identifier(node["id"], "node")
        require(key not in nodes, "The node identities must be unique.")
        require(type(node["op"]) is str and node["op"] in ("copy", "scale", "add_const", "add"),
                "The graph operation is not supported.", "unsupported")
        inputs = _list(node["inputs"], "node inputs", budget)
        require(len(inputs) == (2 if node["op"] == "add" else 1), "The operation input count differs.")
        for view_id in inputs + [node["output"]]:
            identifier(view_id, "node view")
            require(view_id in views, "A node names an unknown view.")
        integer(node["argument"], "operation argument")
        require(node["op"] not in ("copy", "add") or node["argument"] == 0,
                "Copy and add require argument zero.")
        output = views[node["output"]]
        owner = output["owner"]
        require(not owners[owner]["input"], "A node cannot write an input owner.")
        require(output["offset"] == 0 and output["cells"] == owners[owner]["cells"],
                "A node must write one complete owner.")
        require(owner not in producers, "An owner has more than one producer.")
        for view_id in inputs:
            source = views[view_id]
            require(source["cells"] == output["cells"], "The node view dimensions differ.")
            require(source["owner"] != owner, "The graph cannot write in place.")
            if key not in consumers[source["owner"]]:
                consumers[source["owner"]].append(key)
        producers[owner] = key
        nodes[key] = node
    require(all(owner["input"] or key in producers for key, owner in owners.items()),
            "Each noninput owner needs exactly one producer.")
    dependencies = {}
    for key, node in nodes.items():
        dependencies[key] = set()
        for view_id in node["inputs"]:
            owner = views[view_id]["owner"]
            require(owners[owner]["input"] or owner in producers, "A graph input has no producer.")
            if owner in producers:
                dependencies[key].add(producers[owner])
    order, remaining = [], set(nodes)
    while remaining:
        budget.tick(stage="admission")
        ready = [key for key in nodes if key in remaining and dependencies[key].isdisjoint(remaining)]
        require(bool(ready), "The logical graph contains a cycle.")
        order.extend(ready)
        remaining.difference_update(ready)
    domain = _list(graph["input_domain"], "input domain", budget, nonempty=True)
    require(len(domain) <= 256, "The input domain exceeds U8.")
    for value in domain:
        integer(value, "input byte")
    require(len(set(domain)) == len(domain), "The input domain must be unique.")
    outputs = _list(graph["outputs"], "outputs", budget, nonempty=True)
    _unique_ids(outputs, "output view")
    require(all(key in views for key in outputs), "An output names an unknown view.")
    extensions = {key: [] for key in owners}
    annotations = _list(graph["allocation_dependencies"], "allocation dependencies", budget)
    require(len(annotations) <= budget.limits["max_owners"] * budget.limits["max_nodes"],
            "The allocation dependency budget is exhausted.", "exhausted")
    for dependency in annotations:
        fields(dependency, ("owner", "until"), "allocation dependency")
        owner = identifier(dependency["owner"], "dependency owner")
        until = identifier(dependency["until"], "dependency node")
        require(owner in owners and until in nodes, "An allocation dependency names an unknown identity.")
        if until not in extensions[owner]:
            extensions[owner].append(until)
    input_owners = [key for key, owner in owners.items() if owner["input"]]
    input_cells = sum(owners[key]["cells"] for key in input_owners)
    row_count = 1
    for _ in range(input_cells):
        budget.tick(stage="admission")
        row_count *= len(domain)
        require(row_count <= budget.limits["max_input_rows"],
                "The finite input row budget is exhausted.", "exhausted")
    return {"owners": owners, "views": views, "nodes": nodes, "producers": producers,
            "consumers": consumers, "allocation_dependencies": extensions,
            "topological_nodes": order, "input_owners": input_owners,
            "input_cells": input_cells, "input_rows": row_count}


def _plan(graph, plan, data, budget):
    fields(plan, PLAN_FIELDS, "plan")
    _version(plan)
    require(type(plan["graph_sha256"]) is str and plan["graph_sha256"] == identity(graph),
            "The plan graph identity differs.")
    slots = {}
    total_cells = 0
    for slot in _list(plan["slots"], "slots", budget, "max_cells", True):
        fields(slot, ("id", "cells"), "slot")
        key = identifier(slot["id"], "slot")
        require(key not in slots, "The slot identities must be unique.")
        total_cells += _cells(slot["cells"], "slot cells", budget)
        slots[key] = slot
    require(total_cells <= budget.limits["max_cells"], "The slot cell budget is exhausted.", "exhausted")
    streams = _list(plan["streams"], "streams", budget, "max_events", True)
    stream_ids = _unique_ids(streams, "stream")
    events = _list(plan["events"], "events", budget, "max_events", True)
    event_map, starts, finishes, binds, signals = {}, {}, {}, {}, {}
    observations = False
    for event in events:
        require(type(event) is dict, "Each event must be an object.")
        op = event.get("op")
        require(type(op) is str and op in EVENT_FIELDS, "The event operation is not supported.", "unsupported")
        fields(event, ("id", "op", "stream") + EVENT_FIELDS[op], "event")
        key = identifier(event["id"], "event")
        require(key not in event_map, "The event identities must be unique.")
        stream = identifier(event["stream"], "event stream")
        require(stream in stream_ids, "An event names an unknown stream.")
        if op in ("bind", "invalidate"):
            owner = identifier(event["owner"], "event owner")
            require(owner in data["owners"], "An event names an unknown owner.")
            if op == "bind":
                slot = identifier(event["slot"], "bound slot")
                require(slot in slots, "A bind names an unknown slot.")
                require(data["owners"][owner]["cells"] <= slots[slot]["cells"],
                        "The bound owner exceeds its slot.")
                require(owner not in binds, "Each owner requires exactly one bind.")
                binds[owner] = key
        elif op in ("start", "finish"):
            node = identifier(event["node"], "event node")
            require(node in data["nodes"], "An event names an unknown node.")
            inventory = starts if op == "start" else finishes
            require(node not in inventory, "Each node requires one start and one finish.")
            inventory[node] = key
        elif op in ("signal", "wait"):
            signal = identifier(event["event"], "signal")
            if op == "signal":
                require(signal not in signals, "The signal identities must be unique.")
                signals[signal] = key
        elif op == "observe":
            observed = _list(event["views"], "observed views", budget, "max_views", True)
            _unique_ids(observed, "observed view")
            require(all(key in data["views"] for key in observed), "An observation names an unknown view.")
            observations |= set(observed) == set(graph["outputs"])
        event_map[key] = event
    require(set(binds) == set(data["owners"]), "Every owner requires exactly one bind.")
    require(set(starts) == set(data["nodes"]) == set(finishes),
            "Every node requires exactly one start and one finish.")
    require(observations, "The plan weakens the frozen output inventory.")
    for event in events:
        require(event["op"] != "wait" or event["event"] in signals, "A wait names an unknown signal.")
    positions = {event["id"]: index for index, event in enumerate(events)}
    edges, evidence, seen = [], [], set()

    def edge(before, after, kind, **facts):
        budget.tick(stage="admission")
        pair = (before, after)
        if pair not in seen:
            edges.append(list(pair))
            seen.add(pair)
        evidence.append({"before": before, "after": after, "kind": kind, **facts})

    explicit = _list(plan["happens_before"], "happens-before edges", budget)
    require(len(explicit) <= len(events) * len(events), "The dependency count exceeds the event graph.")
    explicit_seen = set()
    for pair in explicit:
        require(type(pair) is list and len(pair) == 2, "Each happens-before edge needs two events.")
        for key in pair:
            identifier(key, "dependency event")
            require(key in event_map, "A happens-before edge names an unknown event.")
        require(tuple(pair) not in explicit_seen, "The explicit happens-before edges must be unique.")
        explicit_seen.add(tuple(pair))
        require(positions[pair[0]] < positions[pair[1]], "An explicit edge contradicts the retained order.")
        edge(*pair, "explicit")
    previous = {}
    for event in events:
        stream = event["stream"]
        if stream in previous:
            edge(previous[stream], event["id"], "stream", stream=stream)
        previous[stream] = event["id"]
        if event["op"] == "wait":
            edge(signals[event["event"]], event["id"], "signal_wait", signal=event["event"])
    for node, start in starts.items():
        edge(start, finishes[node], "task", node=node)
        for view_id in data["nodes"][node]["inputs"]:
            owner = data["views"][view_id]["owner"]
            if owner in data["producers"]:
                edge(finishes[data["producers"][owner]], start, "producer_consumer", owner=owner, view=view_id)
    consumer_views = {owner: [] for owner in data["owners"]}
    last_use = {}
    for owner in data["owners"]:
        uses = [finishes[node] for node in data["consumers"][owner]]
        uses.extend(finishes[node] for node in data["allocation_dependencies"][owner])
        for node in data["consumers"][owner]:
            for view_id in data["nodes"][node]["inputs"]:
                if data["views"][view_id]["owner"] == owner:
                    consumer_views[owner].append({"node": node, "view": view_id,
                                                  "start": starts[node], "finish": finishes[node]})
        for event in events:
            if event["op"] == "observe" and any(
                    data["views"][view]["owner"] == owner
                    for view in event["views"]):
                uses.append(event["id"])
        last_use[owner] = max(uses, key=positions.__getitem__) if uses else None
    return {"slots": slots, "events": event_map, "starts": starts, "finishes": finishes,
            "happens_before": edges, "derived_happens_before": evidence,
            "consumer_views": consumer_views, "last_use": last_use}


def admit(graph, plan, budget=None):
    """Validate the graph and plan, then return their derived finite dependencies."""
    budget = budget if budget is not None else Budget()
    data = _graph(graph, budget)
    execution = _plan(graph, plan, data, budget)
    return {key: data[key] for key in ("consumers", "allocation_dependencies", "topological_nodes",
                                      "input_owners", "input_cells", "input_rows")} | {
        "happens_before": execution["happens_before"],
        "derived_happens_before": execution["derived_happens_before"],
        "producers": data["producers"],
        "consumer_views": execution["consumer_views"],
        "last_use": execution["last_use"],
    }


def input_rows(graph, budget=None):
    """Enumerate all ordered rows in the explicit finite input domain."""
    budget = budget if budget is not None else Budget()
    data = _graph(graph, budget)
    rows = []
    for row in itertools.product(graph["input_domain"], repeat=data["input_cells"]):
        budget.tick(len(row) + 1, stage="reference")
        rows.append(list(row))
    return rows


def _row(graph, row, data):
    require(type(row) is list and len(row) == data["input_cells"], "The input row dimension differs.")
    for value in row:
        integer(value, "row byte")
        require(value in graph["input_domain"], "A row byte is outside the finite domain.")


def _reference(graph, row, data, budget):
    _row(graph, row, data)
    values, cursor = {}, 0
    for owner in data["input_owners"]:
        count = data["owners"][owner]["cells"]
        values[owner] = tuple(row[cursor:cursor + count])
        cursor += count
    for key in data["topological_nodes"]:
        node = data["nodes"][key]
        sources = []
        for view_id in node["inputs"]:
            view = data["views"][view_id]
            sources.append(values[view["owner"]][view["offset"]:view["offset"] + view["cells"]])
        result = []
        for index in range(len(sources[0])):
            budget.tick(stage="reference")
            first = sources[0][index]
            if node["op"] == "copy":
                result.append(first)
            elif node["op"] == "scale":
                result.append((first * node["argument"]) % 256)
            elif node["op"] == "add_const":
                result.append((first + node["argument"]) % 256)
            else:
                result.append((first + sources[1][index]) % 256)
        values[data["views"][node["output"]]["owner"]] = tuple(result)
    outputs = {}
    for key in graph["outputs"]:
        view = data["views"][key]
        outputs[key] = list(values[view["owner"]][view["offset"]:view["offset"] + view["cells"]])
    return {"owners": {key: list(value) for key, value in values.items()}, "outputs": outputs}


def reference(graph, row, budget=None):
    """Evaluate immutable logical owners without physical storage or execution evidence."""
    budget = budget if budget is not None else Budget()
    return _reference(graph, row, _graph(graph, budget), budget)


def _trace_require(condition, detail):
    if not condition:
        raise Problem("fail", detail, "trace")


def _evidence_equal(actual, expected, label):
    try:
        same = canonical(actual) == canonical(expected)
    except (TypeError, ValueError, OverflowError, RecursionError):
        same = False
    _trace_require(same, f"The {label} differs from independent physical evidence.")


def check_trace(graph, plan, row, trace, budget=None):
    """Reconstruct every physical step and retain each concrete semantic violation."""
    budget = budget if budget is not None else Budget()
    data = _graph(graph, budget)
    layout = _plan(graph, plan, data, budget)
    expected = _reference(graph, row, data, budget)
    _trace_require(type(trace) is dict and set(trace) == {
        "schema", "profile", "graph_sha256", "plan_sha256", "input", "steps", "outputs", "complete"
    }, "The trace fields differ from the frozen profile.")
    for key, value in {"schema": 1, "profile": PROFILE, "graph_sha256": identity(graph),
                       "plan_sha256": identity(plan), "input": row}.items():
        _evidence_equal(trace[key], value, f"trace {key}")
    steps = trace["steps"]
    _trace_require(type(steps) is list and len(steps) <= len(plan["events"]),
                   "The trace step count exceeds the plan.")
    _trace_require(type(trace["complete"]) is bool, "The trace complete flag must be boolean.")
    slots = {key: {"id": key, "owner": None, "epoch": 0, "data": [0] * slot["cells"]}
             for key, slot in layout["slots"].items()}
    handles, pending, signals, outputs = {}, {}, set(), {}
    completed, observed, violations = set(), set(), []
    input_values = {key: expected["owners"][key] for key in data["input_owners"]}
    observation_uses = {owner: [] for owner in data["owners"]}
    for position, item in enumerate(plan["events"]):
        if item["op"] == "observe":
            for view_id in item["views"]:
                observation_uses[data["views"][view_id]["owner"]].append((position, view_id))
    fault_seen = False

    def violation(kind, detail, **facts):
        budget.tick(stage="checking")
        violations.append({"kind": kind, "step": index, "event": event["id"], "detail": detail, **facts})

    def stale(view_id, lease, phase, node=None):
        view = data["views"][view_id]
        slot = slots[lease["slot"]]
        if lease["epoch"] != slot["epoch"] or slot["owner"] != view["owner"]:
            violation("view_use_after_free", "The captured view handle does not identify the current slot owner.",
                      view=view_id, owner=view["owner"], slot=lease["slot"], epoch=lease["epoch"],
                      slot_epoch=slot["epoch"], slot_owner=slot["owner"], phase=phase, node=node)

    def protect(slot_id, operation):
        slot = slots[slot_id]
        owner_ids = {slot["owner"]} - {None}
        owner_ids.update(owner for owner, lease in handles.items() if lease["slot"] == slot_id)
        readers = {}
        writers = {}
        for node_id, task in pending.items():
            for view_id, lease in task["inputs"]:
                if lease["slot"] == slot_id:
                    owner = data["views"][view_id]["owner"]
                    owner_ids.add(owner)
                    readers.setdefault(owner, []).append({"node": node_id, "view": view_id,
                                                          "epoch": lease["epoch"], "stream": task["stream"]})
            view_id, lease = task["output"]
            if lease["slot"] == slot_id:
                owner = data["views"][view_id]["owner"]
                owner_ids.add(owner)
                writers.setdefault(owner, []).append({"node": node_id, "view": view_id, "epoch": lease["epoch"]})
        for owner in sorted(owner_ids):
            future = [node for node in data["consumers"][owner] if node not in completed]
            frozen = [key for key in graph["outputs"] if data["views"][key]["owner"] == owner and key not in observed]
            future_observations = sorted({view for position, view in observation_uses[owner] if position > index})
            if readers.get(owner) or writers.get(owner) or future or frozen or future_observations:
                violation("early_reuse", "The storage change precedes a required owner use or observation.",
                          owner=owner, slot=slot_id, epoch=slot["epoch"], operation=operation,
                          pending_readers=readers.get(owner, []), pending_writes=writers.get(owner, []),
                          future_consumers=future, unobserved_views=frozen, future_observations=future_observations)
            extensions = [node for node in data["allocation_dependencies"][owner] if node not in completed]
            if extensions:
                violation("allocation_dependency", "The storage change precedes required allocation completions.",
                          owner=owner, slot=slot_id, epoch=slot["epoch"], until=extensions, operation=operation)

    def access(view_id, lease, values=None):
        view = data["views"][view_id]
        slot = slots[lease["slot"]]
        start, end = view["offset"], view["offset"] + view["cells"]
        if values is not None:
            slot["data"][start:end] = values
        budget.tick(view["cells"] + 1, stage="checking")
        return {"view": view_id, "owner": view["owner"], "slot": lease["slot"],
                "epoch": lease["epoch"], "slot_epoch": slot["epoch"], "slot_owner": slot["owner"],
                "offset": start, "values": list(slot["data"][start:end])}

    for index, step in enumerate(steps):
        budget.tick(stage="checking")
        _trace_require(not fault_seen, "The trace continues after a physical fault.")
        event = plan["events"][index]
        _trace_require(type(step) is dict and set(step) == {
            "event", "reads", "writes", "slots", "pending", "signals", "fault"
        }, f"The trace step {index} fields differ.")
        _evidence_equal(step["event"], event["id"], f"step {index} event")
        try:
            budget.retain(step, stage="checking")
        except (TypeError, ValueError, OverflowError, RecursionError) as error:
            if isinstance(error, Problem):
                raise
            raise Problem("fail", "The trace step is not canonical JSON evidence.", "trace") from error
        reads, writes, fault = [], [], None
        op = event["op"]
        if op == "bind":
            slot_id, owner = event["slot"], event["owner"]
            protect(slot_id, "bind")
            slot = slots[slot_id]
            slot["epoch"] += 1
            slot["owner"] = owner
            slot["data"] = [0] * len(slot["data"])
            if data["owners"][owner]["input"]:
                slot["data"][:data["owners"][owner]["cells"]] = input_values[owner]
            handles[owner] = {"slot": slot_id, "epoch": slot["epoch"]}
        elif op == "start":
            node_id = event["node"]
            node = data["nodes"][node_id]
            busy = [key for key, task in pending.items() if task["stream"] == event["stream"]]
            if busy:
                violation("event_order", "A task starts on a stream with outstanding work.",
                          node=node_id, stream=event["stream"], pending_nodes=busy)
            captured = []
            for view_id in node["inputs"] + [node["output"]]:
                view = data["views"][view_id]
                if view["owner"] not in handles:
                    fault = {"kind": "unbound_owner", "identity": view["owner"]}
                    violation("view_use_after_free", "A task view has no owner handle.",
                              node=node_id, owner=view["owner"], view=view_id, phase="start")
                    break
                lease = dict(handles[view["owner"]])
                stale(view_id, lease, "start", node_id)
                captured.append((view_id, lease))
            for view_id in node["inputs"]:
                owner = data["views"][view_id]["owner"]
                producer = data["producers"].get(owner)
                if producer is not None and producer not in completed:
                    violation("data_dependency", "The consumer starts before its producer completes.",
                              node=node_id, view=view_id, owner=owner, producer=producer,
                              producer_finish=layout["finishes"][producer], consumer_start=event["id"])
            if fault is None:
                pending[node_id] = {"inputs": captured[:-1], "output": captured[-1], "stream": event["stream"]}
        elif op == "finish":
            node_id = event["node"]
            task = pending.get(node_id)
            if task is None:
                fault = {"kind": "missing_task", "identity": node_id}
                violation("event_order", "A finish event has no pending task.", node=node_id)
            else:
                if event["stream"] != task["stream"]:
                    violation("cross_stream_completion", "The finish stream differs from the task start stream.",
                              node=node_id, start_stream=task["stream"], finish_stream=event["stream"],
                              start_event=layout["starts"][node_id])
                for view_id, lease in task["inputs"]:
                    stale(view_id, lease, "finish", node_id)
                    reads.append(access(view_id, lease))
                view_id, lease = task["output"]
                stale(view_id, lease, "finish", node_id)
                node = data["nodes"][node_id]
                result = []
                for cell, first in enumerate(reads[0]["values"]):
                    budget.tick(stage="checking")
                    if node["op"] == "copy":
                        result.append(first)
                    elif node["op"] == "scale":
                        result.append((first * node["argument"]) % 256)
                    elif node["op"] == "add_const":
                        result.append((first + node["argument"]) % 256)
                    else:
                        result.append((first + reads[1]["values"][cell]) % 256)
                writes.append(access(view_id, lease, result))
                del pending[node_id]
                completed.add(node_id)
        elif op == "signal":
            busy = [key for key, task in pending.items() if task["stream"] == event["stream"]]
            if busy:
                violation("event_order", "A signal precedes completion of its stream prefix.",
                          signal=event["event"], stream=event["stream"], pending_nodes=busy)
            signals.add(event["event"])
        elif op == "wait":
            if event["event"] not in signals:
                fault = {"kind": "unsignaled_event", "identity": event["event"]}
                violation("event_order", "The wait blocks because its signal does not exist yet.",
                          signal=event["event"], stream=event["stream"],
                          signal_event=next(item["id"] for item in plan["events"]
                                            if item["op"] == "signal" and item["event"] == event["event"]))
        elif op == "invalidate":
            owner = event["owner"]
            if owner not in handles:
                fault = {"kind": "unbound_owner", "identity": owner}
                violation("view_use_after_free", "Invalidation names an owner without a handle.", owner=owner)
            else:
                lease = handles[owner]
                slot = slots[lease["slot"]]
                if lease["epoch"] != slot["epoch"] or owner != slot["owner"]:
                    violation("view_use_after_free", "Invalidation uses a stale owner handle.",
                              owner=owner, slot=lease["slot"], epoch=lease["epoch"],
                              slot_epoch=slot["epoch"], slot_owner=slot["owner"])
                protect(lease["slot"], "invalidate")
                slot["epoch"] += 1
                slot["owner"] = None
        elif op == "reset":
            if pending:
                violation("reset_pending", "Reset invalidates storage while tasks remain active.",
                          pending_nodes=sorted(pending),
                          pending_readers=[{"node": key, "view": view_id, "owner": data["views"][view_id]["owner"],
                                            "slot": lease["slot"], "epoch": lease["epoch"]}
                                           for key, task in pending.items() for view_id, lease in task["inputs"]])
            for slot_id, slot in slots.items():
                protect(slot_id, "reset")
                slot["epoch"] += 1
                slot["owner"] = None
        elif op == "observe":
            for view_id in event["views"]:
                view = data["views"][view_id]
                owner = view["owner"]
                if owner not in handles:
                    fault = {"kind": "unbound_owner", "identity": owner}
                    violation("view_use_after_free", "The observed view has no owner handle.",
                              owner=owner, view=view_id, phase="observe")
                    break
                lease = handles[owner]
                stale(view_id, lease, "observe")
                producer = data["producers"].get(owner)
                if producer is not None and producer not in completed:
                    violation("data_dependency", "The observation precedes its producer completion.",
                              owner=owner, view=view_id, producer=producer)
                record = access(view_id, lease)
                reads.append(record)
                outputs[view_id] = record["values"]
                observed.add(view_id)
                logical = expected["owners"][owner][view["offset"]:view["offset"] + view["cells"]]
                if record["values"] != logical:
                    violation("output_mismatch", "The observed bytes differ from the immutable logical graph.",
                              owner=owner, view=view_id, slot=lease["slot"], epoch=lease["epoch"],
                              actual=record["values"], expected=logical)
        reconstructed = {"event": event["id"], "reads": reads, "writes": writes,
                         "slots": list(slots.values()), "pending": sorted(pending),
                         "signals": sorted(signals), "fault": fault}
        for key, value in reconstructed.items():
            _evidence_equal(step[key], value, f"step {index} {key}")
        fault_seen = fault is not None
    complete = not fault_seen and len(steps) == len(plan["events"])
    _trace_require(complete or fault_seen, "The trace ends without a physical fault or complete event consumption.")
    _evidence_equal(trace["complete"], complete, "trace complete flag")
    _evidence_equal(trace["outputs"], outputs, "trace outputs")
    missing = [view for view in graph["outputs"] if view not in observed]
    if missing:
        index = len(steps) - 1
        event = plan["events"][max(index, 0)]
        violation("output_mismatch", "The execution does not expose all frozen output views.", missing_views=missing)
    if pending:
        index = len(steps) - 1
        event = plan["events"][max(index, 0)]
        violation("event_order", "The execution ends with incomplete tasks.", pending_nodes=sorted(pending))
    return {"outcome": "counterexample" if violations or not complete else "safe",
            "violations": violations, "steps_checked": len(steps),
            "outputs": outputs, "expected_outputs": expected["outputs"]}

"""Bounded symbolic checks for the integer matrix experiment."""

from collections import Counter
import re

PROFILE = "compiler-lab-u32-matmul-v1"
MAX_INTEGER = (1 << 31) - 1
MAX_DATA_BYTES = 16 * 1024 * 1024
DEFAULT_LIMITS = {"max_nodes": 4096, "max_steps": 200000}
CONTRACT_KEYS = {"schema", "profile", "m", "n", "k", "lda", "ldb", "ldc", "input_alias"}
_IDENTIFIER = re.compile(r"[A-Za-z][A-Za-z0-9_]*\Z")


class ModelError(ValueError):
    def __init__(self, outcome, message):
        self.outcome = outcome
        super().__init__(message)


def _fail(message, outcome="invalid"):
    raise ModelError(outcome, message)


def _integer(value, label, minimum=0):
    if type(value) is not int or not minimum <= value <= MAX_INTEGER:
        _fail(f"{label} must be an integer from {minimum} through {MAX_INTEGER}")
    return value


def _fields(value, keys, label):
    if type(value) is not dict or set(value) != set(keys):
        _fail(f"{label} must contain exactly {sorted(keys)}")


def validate_contract(contract):
    """Validate the frozen profile and return physical word lengths."""
    _fields(contract, CONTRACT_KEYS, "contract")
    if type(contract["schema"]) is not int or contract["schema"] != 1:
        _fail("contract schema must be 1")
    if contract["profile"] != PROFILE or type(contract["profile"]) is not str:
        _fail("unsupported arithmetic profile", "unsupported")
    if type(contract["input_alias"]) is not bool:
        _fail("input_alias must be a boolean")
    if contract["input_alias"]:
        _fail("aliased inputs are unsupported", "unsupported")
    for name in ("m", "n", "k"):
        value = _integer(contract[name], name)
        if not 1 <= value <= 16:
            _fail(f"{name} is outside the supported range 1 through 16", "unsupported")
    for stride, width in (("lda", "k"), ("ldb", "n"), ("ldc", "n")):
        if _integer(contract[stride], stride) < contract[width]:
            _fail(f"{stride} is smaller than its logical row width")
        if contract[stride] > 64:
            _fail(f"{stride} exceeds the supported stride limit of 64", "unsupported")
    lengths = {"A": contract["m"] * contract["lda"],
               "B": contract["k"] * contract["ldb"],
               "C": contract["m"] * contract["ldc"]}
    if sum(lengths.values()) * 4 > MAX_DATA_BYTES:
        _fail("physical data exceeds the 16 MiB bound", "resource_refused")
    return lengths


def check(contract, plan, limits=None):
    """Interpret the AST without candidate coverage or resource claims."""
    lengths = validate_contract(contract)
    bounds = dict(DEFAULT_LIMITS)
    if limits is not None:
        if type(limits) is not dict or not set(limits) <= set(bounds):
            _fail("limits accepts max_nodes and max_steps only")
        for key, value in limits.items():
            _integer(value, f"limit {key}", 1)
            bounds[key] = min(bounds[key], value)
    _fields(plan, {"schema", "name", "tile", "budgets", "program"}, "plan")
    if type(plan["schema"]) is not int or plan["schema"] != 1:
        _fail("plan schema must be 1")
    if type(plan["name"]) is not str or not _IDENTIFIER.fullmatch(plan["name"].replace("-", "_")):
        _fail("plan name must be a safe identifier")
    _fields(plan["tile"], {"m", "n", "k"}, "tile")
    for key, value in plan["tile"].items():
        _integer(value, f"tile {key}", 1)
    _fields(plan["budgets"], {"scratch_bytes", "reads_bytes", "writes_bytes"}, "budgets")
    for key, value in plan["budgets"].items():
        _integer(value, f"budget {key}")

    ast_nodes = 0
    active_variables = set()
    scratch_names = set()

    def visit(depth):
        nonlocal ast_nodes
        ast_nodes += 1
        if depth > 64 or ast_nodes > bounds["max_nodes"]:
            _fail("AST expansion exceeds the node or depth limit", "exhausted")

    def identifier(value, label):
        if type(value) is not str or not _IDENTIFIER.fullmatch(value):
            _fail(f"{label} must be a safe identifier")

    def expression(expr, depth):
        visit(depth)
        if type(expr) is int:
            if not -MAX_INTEGER <= expr <= MAX_INTEGER:
                _fail("expression constant exceeds the arithmetic bound")
        elif type(expr) is str:
            if expr not in active_variables:
                _fail(f"unbound loop variable {expr}")
        elif type(expr) is list and len(expr) == 3 and type(expr[0]) is str and expr[0] in ("+", "-", "*", "min"):
            expression(expr[1], depth + 1)
            expression(expr[2], depth + 1)
        else:
            _fail("invalid expression")

    def cell(value, depth):
        visit(depth)
        if type(value) is not list or len(value) != 2:
            _fail("a cell must contain a buffer and an index")
        identifier(value[0], "buffer")
        expression(value[1], depth + 1)

    def block(body, depth, top=False):
        visit(depth)
        if type(body) is not list:
            _fail("a program body must be a list")
        for node in body:
            visit(depth + 1)
            if type(node) is not dict or type(node.get("op")) is not str:
                _fail("each AST node needs an operation")
            op = node["op"]
            if op == "alloc":
                _fields(node, {"op", "buffer", "elements", "alignment"}, "alloc")
                if not top:
                    _fail("allocations must occur at top level")
                identifier(node["buffer"], "scratch buffer")
                if node["buffer"] in {"A", "B", "C"} | scratch_names:
                    _fail("scratch names must be distinct from all buffers")
                scratch_names.add(node["buffer"])
                _integer(node["elements"], "scratch elements", 1)
                if type(node["alignment"]) is not int or node["alignment"] != 64:
                    _fail("scratch alignment must be 64 bytes")
                if node["elements"] % 16:
                    _fail("scratch capacity must include 64-byte physical padding")
            elif op == "free":
                _fields(node, {"op", "buffer"}, "free")
                if not top:
                    _fail("free must occur at top level")
                identifier(node["buffer"], "scratch buffer")
            elif op == "phase":
                _fields(node, {"op", "name", "body"}, "phase")
                if not top or node["name"] not in ("pack", "compute") or type(node["name"]) is not str:
                    _fail("phases must be pack or compute at top level")
                block(node["body"], depth + 2)
            elif op == "for":
                _fields(node, {"op", "var", "start", "stop", "step", "body"}, "for")
                if top:
                    _fail("loops must occur inside a phase")
                identifier(node["var"], "loop variable")
                if node["var"] in active_variables:
                    _fail("loop variables cannot shadow active variables")
                for key in ("start", "stop", "step"):
                    expression(node[key], depth + 2)
                active_variables.add(node["var"])
                block(node["body"], depth + 2)
                active_variables.remove(node["var"])
            elif op == "set":
                _fields(node, {"op", "dst", "value"}, "set")
                if top:
                    _fail("set must occur inside a phase")
                cell(node["dst"], depth + 2)
                if not (type(node["value"]) is int and node["value"] == 0):
                    cell(node["value"], depth + 2)
            elif op == "mac":
                _fields(node, {"op", "dst", "left", "right"}, "mac")
                if top:
                    _fail("mac must occur inside a phase")
                for key in ("dst", "left", "right"):
                    cell(node[key], depth + 2)
            else:
                _fail(f"unsupported AST operation {op}")

    block(plan["program"], 0, top=True)
    phases = [node["name"] for node in plan["program"] if node["op"] == "phase"]
    if phases not in (["compute"], ["pack", "compute"]):
        _fail("the plan needs one compute phase after an optional pack phase")
    stage = "alloc"
    for node in plan["program"]:
        if node["op"] == "alloc" and stage != "alloc":
            _fail("all allocations must precede phases")
        if node["op"] == "phase":
            if stage == "free":
                _fail("scratch cannot be freed before a phase")
            stage = "phase"
        elif node["op"] == "free":
            stage = "free"

    steps = 0
    environment = {}
    allocations = {}
    live = set()
    memory = {"C": {}}
    packed = set()
    c_sets = set()
    traffic = {phase: {"reads_bytes": 0, "writes_bytes": 0, "buffers": {}}
               for phase in ("pack", "compute")}
    total_reads = 0
    total_writes = 0
    workspace = 0
    peak = 0
    live_bytes = 0
    phase_name = None
    state_units = 0

    def tick(amount=1):
        nonlocal steps
        steps += amount
        if steps > bounds["max_steps"]:
            _fail("execution exceeds the evaluated step limit", "exhausted")

    def evaluate(expr):
        tick()
        if type(expr) is int:
            result = expr
        elif type(expr) is str:
            result = environment[expr]
        else:
            left, right = evaluate(expr[1]), evaluate(expr[2])
            if expr[0] == "+":
                result = left + right
            elif expr[0] == "-":
                result = left - right
            elif expr[0] == "*":
                result = left * right
            else:
                result = min(left, right)
        if not -MAX_INTEGER <= result <= MAX_INTEGER:
            _fail("expression result exceeds the arithmetic bound", "exhausted")
        return result

    def locate(cell_value):
        name, expr = cell_value
        index = evaluate(expr)
        if name not in lengths:
            _fail(f"unknown buffer {name}")
        if name not in ("A", "B", "C") and name not in live:
            _fail(f"scratch buffer {name} is not live")
        if not 0 <= index < lengths[name]:
            _fail(f"index {index} exceeds buffer {name}")
        return name, index

    def account(name, write=False):
        nonlocal total_reads, total_writes
        key = "writes_bytes" if write else "reads_bytes"
        record = traffic[phase_name]
        record[key] += 4
        record["buffers"].setdefault(name, {"reads_bytes": 0, "writes_bytes": 0})[key] += 4
        if write:
            total_writes += 4
        else:
            total_reads += 4
        if total_reads > plan["budgets"]["reads_bytes"] or total_writes > plan["budgets"]["writes_bytes"]:
            _fail("computed traffic exceeds a declared budget", "resource_refused")

    def load(address):
        name, index = address
        if phase_name == "pack" and name != "B":
            _fail("pack can read only immutable B")
        account(name)
        if name == "A":
            return ("A", index // contract["lda"], index % contract["lda"])
        if name == "B":
            return ("B", index // contract["ldb"], index % contract["ldb"])
        if index not in memory[name]:
            _fail(f"read before initialization in {name}[{index}]")
        return memory[name][index]

    def store(address, value, is_set=False):
        nonlocal state_units
        name, index = address
        if name in ("A", "B"):
            _fail("input buffers are read-only")
        if phase_name == "pack":
            if name == "C":
                _fail("pack must write only scratch")
            packed.add(name)
        elif name in packed:
            _fail("compute cannot change packed input scratch")
        if name == "C":
            if index % contract["ldc"] >= contract["n"]:
                _fail("C row padding must remain unchanged")
            if is_set:
                if index in c_sets:
                    _fail(f"overlapping output initialization at C[{index}]")
                c_sets.add(index)
        account(name, write=True)
        previous = memory[name].get(index)
        old_units = len(previous) + 1 if isinstance(previous, Counter) else int(previous is not None)
        new_units = len(value) + 1 if isinstance(value, Counter) else 1
        if state_units - old_units + new_units > 65536:
            _fail("symbolic memory exceeds the fixed state-unit bound", "exhausted")
        state_units += new_units - old_units
        if isinstance(value, Counter):
            tick(len(value))
        memory[name][index] = value.copy() if isinstance(value, Counter) else value

    def execute(body):
        nonlocal phase_name, workspace, peak, live_bytes, state_units
        for node in body:
            tick()
            op = node["op"]
            if op == "alloc":
                name = node["buffer"]
                size = node["elements"] * 4
                if live_bytes + size > plan["budgets"]["scratch_bytes"]:
                    _fail("aligned live scratch exceeds the declared budget", "resource_refused")
                if workspace + size > MAX_DATA_BYTES:
                    _fail("scratch workspace exceeds the native payload bound", "resource_refused")
                allocations[name] = {"offset_bytes": workspace, "elements": node["elements"], "alignment": 64}
                workspace += size
                live_bytes += size
                peak = max(peak, live_bytes)
                lengths[name] = node["elements"]
                memory[name] = {}
                live.add(name)
            elif op == "free":
                name = node["buffer"]
                if name not in live:
                    _fail(f"free of non-live buffer {name}")
                live.remove(name)
                live_bytes -= lengths[name] * 4
                state_units -= sum(len(value) + 1 if isinstance(value, Counter) else 1 for value in memory[name].values())
                memory[name].clear()
            elif op == "phase":
                phase_name = node["name"]
                execute(node["body"])
                if phase_name == "pack":
                    for name in packed:
                        if len(memory[name]) != lengths[name]:
                            _fail(f"pack must initialize all physical cells of {name}")
            elif op == "for":
                start, stop, step = (evaluate(node[key]) for key in ("start", "stop", "step"))
                if start < 0 or stop < 0 or step <= 0:
                    _fail("loops need nonnegative bounds and a positive step")
                count = max(0, (stop - start + step - 1) // step)
                if count > bounds["max_steps"] - steps:
                    _fail("loop expansion exceeds the evaluated step limit", "exhausted")
                for value in range(start, stop, step):
                    tick()
                    environment[node["var"]] = value
                    execute(node["body"])
                environment.pop(node["var"], None)
            elif op == "set":
                address = locate(node["dst"])
                value = Counter() if type(node["value"]) is int else load(locate(node["value"]))
                store(address, value, is_set=True)
            elif op == "mac":
                address = locate(node["dst"])
                left = load(locate(node["left"]))
                right = load(locate(node["right"]))
                previous = load(address)
                if phase_name != "compute" or not isinstance(previous, Counter):
                    _fail("mac requires an independently initialized accumulator in compute")
                if type(left) is not tuple or type(right) is not tuple or {left[0], right[0]} != {"A", "B"}:
                    _fail("mac operands must carry one A tag and one B tag")
                a, b = (left, right) if left[0] == "A" else (right, left)
                tick(len(previous))
                result = previous.copy()
                result[(a[1], a[2], b[1], b[2])] += 1
                store(address, result)

    execute(plan["program"])
    if live:
        _fail("every scratch allocation needs a matching free")
    contributions = {}
    for i in range(contract["m"]):
        for j in range(contract["n"]):
            index = i * contract["ldc"] + j
            expected = Counter({(i, k, k, j): 1 for k in range(contract["k"])})
            actual = memory["C"].get(index)
            if index not in c_sets or actual != expected:
                _fail(f"C[{i},{j}] does not contain exactly the required contribution multiset")
            contributions[str(index)] = [actual[(i, k, k, j)] for k in range(contract["k"])]
    return {"outcome": "valid", "bounded": True, "scratch_peak_bytes": peak,
            "workspace_bytes": workspace, "allocations": allocations, "traffic": traffic,
            "total_reads_bytes": total_reads, "total_writes_bytes": total_writes,
            "steps": steps, "contributions": contributions}

"""Versioned byte alias cases and the independent interpreter."""

import json
import re
import sys

PROFILE = "defined-alias-bytes-v1"
VERSION = 1
GENERATOR_VERSION = 1
GEOMETRIES = ("identical", "disjoint", "adjacent", "contained", "partial-overlap")
WIDTHS = (1, 2, 4, 8)
VIEWS = ("a", "b")
U64_MAX = (1 << 64) - 1
MAX_INDEX = sys.maxsize


def encode(value):
    return (json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n").encode()


def decode(data):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError(f"duplicate JSON key: {key}")
            result[key] = value
        return result

    def invalid(value):
        raise ValueError(f"invalid JSON value: {value}")

    return json.loads(data, object_pairs_hook=unique, parse_constant=invalid)


def fields(obj, keys, label):
    if not isinstance(obj, dict) or obj.keys() != set(keys):
        raise ValueError(f"invalid {label} fields")


def integer(value, minimum, maximum, label):
    if type(value) is not int or not minimum <= value <= maximum:
        raise ValueError(f"invalid {label}: expected integer in [{minimum}, {maximum}]")
    return value


def endpoint(base, length, label):
    integer(base, 0, MAX_INDEX, f"{label} base")
    integer(length, 0, MAX_INDEX - base, f"{label} length or endpoint overflow")
    return base + length


def validate(case):
    fields(case, ("profile", "version", "generator_version", "seed", "initial", "views",
                  "instructions", "inputs"), "case")
    if case["profile"] != PROFILE:
        raise ValueError("unsupported case profile")
    integer(case["version"], VERSION, VERSION, "case version")
    integer(case["generator_version"], GENERATOR_VERSION, GENERATOR_VERSION, "generator version")
    integer(case["seed"], 0, U64_MAX, "seed")
    image = case["initial"]
    if not isinstance(image, str) or not re.fullmatch(r"(?:[0-9a-f]{2}){8,64}", image):
        raise ValueError("initial must contain 8 to 64 lowercase hex bytes")
    size = len(image) // 2

    fields(case["views"], VIEWS, "views")
    for name, view in case["views"].items():
        fields(view, ("base", "length"), f"view {name}")
        base, length = view["base"], view["length"]
        end = endpoint(base, length, f"view {name}")
        if not length or base < 1 or end > size - 1:
            raise ValueError(f"view {name} must be nonempty and inside both guards")

    instructions = case["instructions"]
    if not isinstance(instructions, list) or not 1 <= len(instructions) <= 32:
        raise ValueError("expected 1 to 32 instructions")
    for index, instruction in enumerate(instructions):
        label = f"instruction {index}"
        op = instruction.get("op") if isinstance(instruction, dict) else None
        if op == "xor":
            fields(instruction, ("op", "value"), label)
            integer(instruction["value"], 0, U64_MAX, f"{label} XOR literal")
        elif op in ("load", "store"):
            fields(instruction, ("op", "view", "offset", "width"), label)
            name, offset, width = (instruction[key] for key in ("view", "offset", "width"))
            if name not in VIEWS or type(width) is not int or width not in WIDTHS:
                raise ValueError(f"invalid {label} view or width")
            view = case["views"][name]
            integer(offset, 0, view["length"], f"{label} offset")
            if width > view["length"] - offset:
                raise ValueError(f"{label} exceeds view {name}")
            start = endpoint(view["base"], offset, label)
            endpoint(start, width, label)
        else:
            raise ValueError(f"unsupported {label} operation")

    inputs = case["inputs"]
    if not isinstance(inputs, list) or not 1 <= len(inputs) <= 128:
        raise ValueError("expected 1 to 128 input rows")
    for index, value in enumerate(inputs):
        integer(value, 0, U64_MAX, f"input {index}")
    return case


def relation(a, b):
    """Classify two nonempty half-open intervals."""
    lower, upper = max(a[0], b[0]), min(a[1], b[1])
    shared = max(0, upper - lower)
    if a[0] == b[0] and a[1] == b[1]:
        return "identical", shared
    if lower > upper:
        return "disjoint", shared
    if not shared:
        return "adjacent", shared
    if (a[0] <= b[0] and b[1] <= a[1]) or (b[0] <= a[0] and a[1] <= b[1]):
        return "contained", shared
    return "partial-overlap", shared


def geometry(case):
    validate(case)
    spans = {name: [view["base"], view["base"] + view["length"]]
             for name, view in case["views"].items()}
    kind, shared = relation(spans["a"], spans["b"])
    stores, witnesses = [], []
    for index, instruction in enumerate(case["instructions"]):
        if instruction["op"] == "xor":
            continue
        name = instruction["view"]
        start = spans[name][0] + instruction["offset"]
        access = [start, start + instruction["width"]]
        if instruction["op"] == "store":
            stores.append((index, name, access))
            continue
        for store, store_view, store_access in stores:
            access_kind, shared_bytes = relation(store_access, access)
            if store_view != name and access_kind == "partial-overlap":
                witnesses.append(dict(store=store, load=index, shared_bytes=shared_bytes,
                                      store_range=store_access, load_range=access))
    return dict(kind=kind, ranges=spans, shared_bytes=shared, partial_access_witnesses=witnesses)


def access(op, view, offset, width):
    return dict(op=op, view=view, offset=offset, width=width)


def make_case(seed, initial, views, instructions, inputs):
    return validate(dict(profile=PROFILE, version=VERSION, generator_version=GENERATOR_VERSION,
                         seed=seed, initial=initial.hex(),
                         views={name: dict(base=start, length=end - start)
                                for name, (start, end) in zip(VIEWS, views)},
                         instructions=instructions, inputs=inputs))


def fixed_cases():
    """Return the fixed geometry corpus in both view orders."""
    layouts = (
        ("identical", (2, 10), (2, 10)),
        ("disjoint", (1, 6), (9, 14)),
        ("adjacent", (1, 7), (7, 13)),
        ("contained", (2, 13), (5, 9)),
        ("partial-overlap", (2, 10), (5, 13)),
    )
    result = {}
    for kind, a, b in layouts:
        rows = [0x44332211, U64_MAX, 0x44332211]
        result[f"{kind}-forward"] = make_case(
            0, bytes(range(16)), (a, b), [access("store", "a", 1, 4), access("load", "b", 0, 4)],
            rows.copy(),
        )
        first, second = ("b", "a") if kind == "identical" else VIEWS
        result[f"{kind}-reverse"] = make_case(
            0, bytes(range(16)), (b, a), [access("store", first, 0, 4), access("load", second, 1, 4)],
            rows.copy(),
        )
    return result


DIRECTED = "partial-overlap-forward"


class Generator:
    """SplitMix64 fixes the seed stream across Python versions."""

    def __init__(self, seed):
        self.state = seed

    def word(self):
        self.state = (self.state + 0x9E3779B97F4A7C15) & U64_MAX
        value = self.state
        value = ((value ^ (value >> 30)) * 0xBF58476D1CE4E5B9) & U64_MAX
        value = ((value ^ (value >> 27)) * 0x94D049BB133111EB) & U64_MAX
        return value ^ (value >> 31)

    def below(self, limit):
        return self.word() % limit


def generate(seed, kind="partial-overlap", rows=8, reverse=False):
    integer(seed, 0, U64_MAX, "seed")
    integer(rows, 1, 128, "input row count")
    if kind not in GEOMETRIES:
        raise ValueError("unsupported geometry")
    rng = Generator(seed)
    size = 8 + rng.below(57)
    cuts = list(range(1, size))
    for i in range(4):
        j = i + rng.below(len(cuts) - i)
        cuts[i], cuts[j] = cuts[j], cuts[i]
    p, q, r, s = sorted(cuts[:4])
    views = {
        "identical": ((p, s), (p, s)),
        "disjoint": ((p, q), (r, s)),
        "adjacent": ((p, q), (q, s)),
        "contained": ((p, s), (q, r)),
        "partial-overlap": ((p, r), (q, s)),
    }[kind]
    if reverse:
        views = views[::-1]
    kinds = ("load", "store", "xor")
    ops = [*kinds, *(kinds[rng.below(len(kinds))] for _ in range(rng.below(30)))]
    for i in range(len(ops) - 1, 0, -1):
        j = rng.below(i + 1)
        ops[i], ops[j] = ops[j], ops[i]
    instructions = []
    for op in ops:
        if op == "xor":
            instructions.append(dict(op=op, value=rng.word()))
            continue
        v = rng.below(2)
        length = views[v][1] - views[v][0]
        widths = [width for width in WIDTHS if width <= length]
        width = widths[rng.below(len(widths))]
        instructions.append(access(op, VIEWS[v], rng.below(length - width + 1), width))
    return make_case(seed, bytes(rng.below(256) for _ in range(size)), views, instructions,
                     [rng.word() for _ in range(rows)])


def interpret(case):
    validate(case)
    initial = bytes.fromhex(case["initial"])
    result = []
    for index, value in enumerate(case["inputs"]):
        image = bytearray(initial)
        acc = value
        for instruction in case["instructions"]:
            op = instruction["op"]
            if op == "xor":
                acc ^= instruction["value"]
                continue
            width = instruction["width"]
            start = case["views"][instruction["view"]]["base"] + instruction["offset"]
            end = start + width
            if op == "load":
                acc = int.from_bytes(image[start:end], "little")
            else:
                image[start:end] = (acc % (1 << (8 * width))).to_bytes(width, "little")
        result.append(dict(index=index, input=f"{value:016x}", scalar=f"{acc:016x}", bytes=image.hex()))
    return result

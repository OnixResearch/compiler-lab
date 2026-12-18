"""Rank-two tensor rules over the bounded wrapping-u32 matrix contract."""

from collections import Counter
from dataclasses import dataclass, replace
from itertools import product

from extensions.integer_matmul import model, reference

DOUBLE = "double-transpose"
PRODUCT = "transposed-product"
SCRATCH = "$product"
MODULUS = 1 << 32


class Refusal(model.ModelError):
    def __init__(self, outcome, reason, detail):
        super().__init__(outcome, detail)
        self.reason = reason


def require(condition, outcome, reason, detail):
    if not condition:
        raise Refusal(outcome, reason, detail)


@dataclass(frozen=True)
class Layout:
    # Strides are in words. A view shares its owner's allocation.
    owner: str
    shape: tuple
    strides: tuple
    dtype: str = "u32"

    def transpose(self):
        return replace(self, shape=self.shape[::-1], strides=self.strides[::-1])

    def offset(self, row, col):
        return row * self.strides[0] + col * self.strides[1]

    @property
    def words(self):
        """Return the capacity of an owned row-major layout, not a view."""
        return self.shape[0] * self.strides[0]


@dataclass(frozen=True)
class Graph:
    op: str
    layout: Layout
    args: tuple = ()

    def transpose(self):
        return Graph("transpose", self.layout.transpose(), (self,))


@dataclass(frozen=True)
class Stage:
    dst: Layout
    left: Layout
    right: Layout = None  # A copy has no right operand.
    terms: tuple = ()


@dataclass(frozen=True)
class Case:
    rule: str
    a: Layout
    b: Layout
    out: Layout
    product_stride: int
    a_words: tuple
    b_words: tuple


@dataclass(frozen=True)
class Admission:
    case: Case
    contract: dict
    source: Graph
    extracted: Graph
    storage: dict
    limits: dict
    identity: tuple
    rewrite: tuple


def cells(layout):
    return product(*(range(length) for length in layout.shape))


def owned(layout):
    require(layout.dtype == "u32", "unsupported", "element_type", "Only wrapping u32 is supported.")
    require(type(layout.owner) is str and 0 < len(layout.owner) <= 32 and layout.owner.isascii()
            and layout.owner.isidentifier(), "invalid", "owner_id", "An owner needs a valid identity.")
    require(type(layout.shape) is tuple and len(layout.shape) == 2
            and all(type(dim) is int for dim in layout.shape), "invalid", "rank_or_shape", "Expected two integer dimensions.")
    require(all(1 <= dim <= 16 for dim in layout.shape), "unsupported", "dimension_limit",
            "Each dimension must be in 1 through 16.")
    require(type(layout.strides) is tuple and len(layout.strides) == 2
            and all(type(stride) is int for stride in layout.strides) and layout.strides[1] == 1,
            "unsupported", "owned_layout", "Owned tensors need unit column stride.")
    require(layout.strides[0] >= layout.shape[1], "invalid", "stride_overlap", "Physical rows overlap.")
    require(layout.strides[0] <= 64, "unsupported", "stride_limit", "Row stride exceeds 64 words.")


def bounds(limits):
    caps = model.DEFAULT_LIMITS
    require(limits is None or (type(limits) is dict and set(limits) <= set(caps)),
            "invalid", "limits", "Expected max_nodes and max_steps limits.")
    result = caps.copy()
    for key, value in (limits or {}).items():
        require(type(value) is int and 1 <= value <= model.MAX_INTEGER, "invalid", "limits", "Invalid work limit.")
        result[key] = min(value, caps[key])
    return result


def locations(view, backing):
    """Check the bounded physical map of a graph view against its owner."""
    offsets = set()
    for row, col in cells(view):
        offset = view.offset(row, col)
        physical_row, physical_col = divmod(offset, backing.strides[0])
        require(0 <= physical_row < backing.shape[0] and physical_col < backing.shape[1]
                and offset not in offsets, "invalid", "view_map", "A view needs a distinct logical word per cell.")
        offsets.add(offset)


def graph_nodes(graph):
    yield graph
    for arg in graph.args:
        yield from graph_nodes(arg)


def admit(case, limits=None):
    """Check preconditions before the experiment can validate an equality."""
    limits = bounds(limits)
    require(case.rule in (DOUBLE, PRODUCT), "unsupported", "rule", "Unknown tensor rule.")
    for layout in (case.a, case.b, case.out):
        owned(layout)
    require(len({case.a.owner, case.b.owner, case.out.owner}) == 3, "unsupported", "owner_alias",
            "Inputs and output must have distinct owners.")
    m, k = case.a.shape
    bk, n = case.b.shape
    require(k == bk, "invalid", "inner_dimension", "A columns must equal B rows.")
    shape = (n, m) if case.rule == PRODUCT else (m, k)
    require(case.out.shape == shape, "invalid", "output_shape", f"Expected output shape {shape}.")
    intermediate = Layout(SCRATCH, (m, n), (case.product_stride, 1))
    stride = intermediate.strides[0]
    require(type(stride) is int and stride >= n, "invalid", "stride_overlap", "Product rows overlap.")
    require(stride <= 64, "unsupported", "stride_limit", "Product row stride exceeds 64 words.")
    contract = {"schema": 1, "profile": model.PROFILE, "m": m, "n": n, "k": k,
                "lda": case.a.strides[0], "ldb": case.b.strides[0], "ldc": stride, "input_alias": False}
    lengths = model.validate_contract(contract)
    storage = {layout.owner: layout for layout in (case.a, case.b, case.out)}
    a, b = (Graph("input", layout) for layout in (case.a, case.b))
    if case.rule == PRODUCT:
        storage[SCRATCH] = intermediate
        source = Graph("matmul", intermediate, (a, b)).transpose()
        extracted = Graph("matmul", case.out, (b.transpose(), a.transpose()))
        terms = tuple(range(k))
        identity = (Stage(intermediate, a.layout, b.layout, terms), Stage(case.out, source.layout))
        rewrite = (Stage(case.out, *(arg.layout for arg in extracted.args), terms),)
    else:
        source = a.transpose().transpose()
        extracted = a
        identity = (Stage(case.out, source.layout),)
        rewrite = (Stage(case.out, extracted.layout),)
    require(sum(layout.words for layout in storage.values()) * 4 <= model.MAX_DATA_BYTES,
            "resource_refused", "physical_bytes", "Tensor storage exceeds the matrix payload bound.")
    nodes = tuple(graph_nodes(source)) + tuple(graph_nodes(extracted))
    require(len(nodes) + len(identity) + len(rewrite) <= limits["max_nodes"], "exhausted", "node_limit",
            "Graph and schedule exceed max_nodes.")
    # Include all graph map cells and both plans in the preflight work bound.
    map_steps = sum(node.layout.shape[0] * node.layout.shape[1] for node in nodes)
    steps = map_steps + sum(stage_steps(stage) for stage in (*identity, *rewrite))
    require(steps <= limits["max_steps"], "exhausted", "step_limit", "Graph and schedule exceed max_steps.")
    for node in nodes:
        locations(node.layout, storage[node.layout.owner])
    for words, size, name in ((case.a_words, lengths["A"], "A"), (case.b_words, lengths["B"], "B")):
        require(type(words) in (list, tuple) and len(words) == size
                and all(type(word) is int and 0 <= word < MODULUS for word in words),
                "invalid", "input_words", f"{name} needs exactly {size} physical u32 words.")
    return Admission(case, contract, source, extracted, storage, limits, identity, rewrite)


def stage_steps(stage):
    rows, cols = stage.dst.shape
    # A write and either a copy read or two reads and a MAC per term.
    return rows * cols * (2 if stage.right is None else 1 + 3 * len(stage.terms))


def wide_output(admission):
    """Use source algebra and layout only. Do not consult either schedule."""
    case, contract = admission.case, admission.contract
    expected = [reference.SENTINEL] * case.out.words
    if case.rule == PRODUCT:
        ab = reference.expected(contract, case.a_words, case.b_words)
        for row, col in cells(case.out):
            expected[row * case.out.strides[0] + col] = ab[col * contract["ldc"] + row]
    else:
        for row, col in cells(case.out):
            expected[row * case.out.strides[0] + col] = case.a_words[row * contract["lda"] + col]
    return expected


def check_output(layout, actual, expected, route):
    require(len(actual) == layout.words, "numerical_mismatch", "output_length", f"{route} output length differs.")
    for index in range(layout.words):
        if index % layout.strides[0] >= layout.shape[1]:
            require(actual[index] == reference.SENTINEL, "numerical_mismatch", "padding_value",
                    f"{route} changed output padding at word {index}.")
        else:
            require(actual[index] == expected[index], "numerical_mismatch", "output_value",
                    f"{route} changed the logical value at word {index}.")


def check_plan(admission, plan, expected):
    """Check concrete addresses, symbolic contributions, and physical u32 output."""
    case, storage, limits = admission.case, admission.storage, admission.limits
    require(len(plan) <= limits["max_nodes"], "exhausted", "node_limit", "Schedule exceeds max_nodes.")
    inputs = {case.a.owner: case.a_words, case.b.owner: case.b_words}
    memory = {}
    actual = [reference.SENTINEL] * case.out.words
    cost = dict(scratch_bytes=0, copy_bytes=0, macs=0, read_bytes=0, write_bytes=0)
    steps = 0

    def address(view, row, col, write=False):
        require(0 <= row < view.shape[0] and 0 <= col < view.shape[1], "invalid", "wrong_map",
                "Index exceeds the view shape.")
        backing = storage.get(view.owner)
        offset = view.offset(row, col)
        require(backing is not None and 0 <= offset < backing.words, "invalid", "wrong_map",
                "Index exceeds its physical owner.")
        if offset % backing.strides[0] >= backing.shape[1]:
            reason = "padding_write" if write else "padding_read"
            raise Refusal("invalid", reason, f"Schedule addresses padding at {view.owner}[{offset}].")
        return view.owner, offset

    def read(view, row, col):
        key = address(view, row, col)
        cost["read_bytes"] += 4
        if key[0] in inputs:
            return key, inputs[key[0]][key[1]]
        require(key in memory, "invalid", "uninitialized_read", "Schedule reads before initialization.")
        return memory[key]

    for stage in plan:
        require(stage.dst.owner not in inputs and stage.dst.owner in storage, "invalid", "write_owner",
                "Only output or scratch can receive writes.")
        require(all(type(dim) is int and 1 <= dim <= 16 for dim in stage.dst.shape), "invalid", "wrong_map",
                "Schedule destination exceeds the shape bound.")
        steps += stage_steps(stage)
        require(steps <= limits["max_steps"], "exhausted", "step_limit", "Schedule exceeds max_steps.")
        if stage.dst.owner == SCRATCH:
            cost["scratch_bytes"] = storage[SCRATCH].words * 4
        if stage.right is not None:
            require(len(stage.terms) == admission.contract["k"]
                    and all(type(term) is int for term in stage.terms)
                    and set(stage.terms) == set(range(admission.contract["k"])),
                    "invalid", "incomplete_dot", "Dot terms must cover each reduction index once.")
        for row, col in cells(stage.dst):
            key = address(stage.dst, row, col, write=True)
            require(key not in memory, "invalid", "duplicate_write", f"Schedule repeats a write at {key}.")
            if stage.right is None:
                symbol, value = read(stage.left, row, col)
                cost["copy_bytes"] += 4
            else:
                symbol, value = Counter(), 0
                for term in stage.terms:
                    left, a_word = read(stage.left, row, term)
                    right, b_word = read(stage.right, term, col)
                    require(isinstance(left, tuple) and isinstance(right, tuple)
                            and {left[0], right[0]} == set(inputs), "invalid", "dot_operands",
                            "Each contribution needs one original A word and one original B word.")
                    symbol[(left, right) if left[0] == case.a.owner else (right, left)] += 1
                    value = (value + a_word * b_word) % MODULUS
                    cost["macs"] += 1
            memory[key] = symbol, value
            cost["write_bytes"] += 4
            if key[0] == case.out.owner:
                actual[key[1]] = value

    c = admission.contract
    writes = []
    for row, col in cells(case.out):
        index = row * case.out.strides[0] + col
        key = case.out.owner, index
        require(key in memory, "invalid", "missing_write", f"No write to logical output word {index}.")
        if case.rule == PRODUCT:
            required = Counter({((case.a.owner, col * c["lda"] + term), (case.b.owner, term * c["ldb"] + row)): 1
                                for term in range(c["k"])})
        else:
            required = case.a.owner, row * c["lda"] + col
        require(memory[key][0] == required, "invalid", "wrong_map", f"Wrong contributions at output [{row},{col}].")
        writes.append(index)
    check_output(case.out, actual, expected, "Interpreter")
    return {"output": actual, "output_write_words": writes, "cost": cost, "steps": steps}


def compare_cost(identity, rewrite):
    names = identity.keys()
    smaller = any(rewrite[name] < identity[name] for name in names)
    larger = any(rewrite[name] > identity[name] for name in names)
    return "tradeoff" if smaller and larger else "win" if smaller else "loss" if larger else "tie"

"""Version 1 public schema and canonical identities for compiler-lab datasets."""

import hashlib
import json
import re

import pyarrow as pa


MAX_WORD = (1 << 64) - 1
SCALAR_RULE = "x XOR rotate_left_u64(y,17), modulo 2^64"
OBSERVED_RULE = ("h XOR rotate_left_u64(y,17), modulo 2^64, where h starts at 0 "
                 "and becomes rotate_left_u64(h,7) XOR x after every step")
OBSERVED_FIELDS = {
    "case_schema": 2,
    "operands": "mixed is y XOR immediate, constant is the immediate, input is y, "
                "first is the first argument, saved reads a slot that a save step wrote, "
                "and a slot without a save holds 0",
    "narrow_rule": "a narrow step applies its operation to the low bits of x and "
                   "of the operand, masks shift counts to bits - 1, and then "
                   "sign-extends or zero-extends the low bits of the result",
    "division_rule": "a zero divisor keeps x, and signed division of the minimum by -1 keeps x",
}
BUFFER_FIELDS = {
    "output_initialization": "zero before each call",
    "observations": "return word followed by output words in index order",
    "arguments": "X0=x, X1=y, X2=read-only input pointer, X3=distinct writable output pointer",
}
OPERATIONS_V1 = frozenset("add sub mul xor and or shl shr signed_shr rotate_left".split())
OPERATIONS = OPERATIONS_V1 | frozenset(
    "unsigned_div signed_div unsigned_rem signed_rem unsigned_min unsigned_max signed_min "
    "signed_max leading_zeros trailing_zeros pop_count byte_swap".split())


def required(name, typ):
    return pa.field(name, typ, nullable=False)


def ordered(typ):
    return pa.list_(required("element", typ))


TEXT, WORD, COUNT, BOOL = pa.string(), pa.uint64(), pa.uint32(), pa.bool_()
FEATURES = ordered(TEXT)
OPERAND = pa.struct([required("kind", TEXT), pa.field("slot", COUNT)])
ARM = pa.struct([required("label", WORD), required("op", TEXT), required("immediate", WORD)])
DEFAULT_ARM = pa.struct([required("op", TEXT), required("immediate", WORD)])
# The tag selects the applicable fields. Unused and omitted fields are null.
STEP = pa.struct([required("kind", TEXT)] + [pa.field(name, typ) for name, typ in (
    ("op", TEXT), ("immediate", WORD), ("operand", OPERAND), ("wide", BOOL),
    ("condition", TEXT), ("pivot", WORD), ("then_op", TEXT), ("else_op", TEXT),
    ("mask", WORD), ("select", BOOL), ("limit", COUNT), ("cases", ordered(ARM)),
    ("default", DEFAULT_ARM), ("index", COUNT), ("slot", COUNT), ("bits", COUNT), ("signed", BOOL),
)])
BUFFERS = pa.struct([required("input_len", COUNT), required("output_len", COUNT)] +
                    [required(name, TEXT) for name in BUFFER_FIELDS])
SPECIFICATION = pa.struct([
    required("schema", COUNT), required("word_bits", COUNT), required("steps", ordered(STEP)),
    required("arithmetic", TEXT), required("shift_mask", COUNT), required("final_rule", TEXT),
    pa.field("case_schema", COUNT), pa.field("operands", TEXT), pa.field("narrow_rule", TEXT),
    pa.field("division_rule", TEXT), pa.field("buffers", BUFFERS),
])
PROMPT = pa.struct([required("source", TEXT), required("specification", SPECIFICATION),
                    required("abi", TEXT), required("entry", TEXT), required("target", TEXT),
                    required("target_features", FEATURES)])
CONFIGURATION = pa.struct([required(name, TEXT) for name in (
    "compiler", "compiler_lab_executable_sha256", "optimization", "flags",
)] + [required("isa_flags", FEATURES)])
COMMON = [required("semantic_identity", TEXT), required("structural_identity", TEXT),
          required("prompt", PROMPT)]
TEACHER_SCHEMA = pa.schema(COMMON + [required("teacher", pa.struct([
    required("assembly", TEXT), required("final_bytes", pa.binary()), required("bytes_sha256", TEXT),
    required("configuration", CONFIGURATION),
]))])
PROMPTS_SCHEMA = pa.schema(COMMON + [required("teacher_byte_overlap", TEXT)])


def require(condition, description):
    if not condition:
        raise ValueError(description)


def obj(value):
    require(isinstance(value, dict), "expected an object")
    return value


def array(value):
    require(isinstance(value, list), "expected an array")
    return value


def uint(value, limit=MAX_WORD):
    require(type(value) is int and 0 <= value <= limit, "invalid unsigned integer")
    return value


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def digest(value):
    require(isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value), "invalid SHA-256")
    return value


def canonical(value):
    # serde_json::Value uses sorted object keys. It writes words as decimal integers.
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def validate_step(step, observed, buffers):
    obj(step)
    kind = step.get("kind")
    variants = {
        "scalar": ("op immediate", "operand wide"),
        "branch": ("condition pivot then_op else_op immediate", "operand mask select"),
        "loop": ("limit op immediate", "operand"),
        "switch": ("cases default", ""),
        "load": ("index", ""), "store": ("index", ""), "save": ("slot", ""),
        "narrow": ("bits signed op immediate", "operand"),
    }
    require(isinstance(kind, str) and kind in variants, "invalid step tag")
    needed, optional = (set(fields.split()) for fields in variants[kind])
    actual = set(step) - {"kind"}
    require(needed <= actual <= needed | optional, "invalid fields for step tag")
    require(observed or (not actual & optional and kind not in {"save", "narrow"}),
            "schema 1 step uses a schema 2 field or tag")
    ops = OPERATIONS if observed else OPERATIONS_V1

    def op(value):
        require(isinstance(value, str) and value in ops, "invalid operation")

    for key in ("op", "then_op", "else_op"):
        if key in step:
            op(step[key])
    for key in ("immediate", "pivot", "mask"):
        if key in step:
            uint(step[key])
    if "operand" in step:
        operand = step["operand"]
        if isinstance(operand, dict):
            require(set(operand) == {"saved"}, "invalid saved operand")
            uint(operand["saved"], 3)
        else:
            require(operand in ("constant", "input", "first"), "invalid canonical operand")
    for flag in ("wide", "select"):
        if flag in step:
            require(step[flag] is True, "explicit default is not canonical")
    if kind == "branch":
        require(step["condition"] in ("equal", "unsigned_less", "signed_less"), "invalid condition")
        if "mask" in step:
            require(step["condition"] == "equal" and step["mask"] != MAX_WORD, "invalid branch mask")
    elif kind == "loop":
        uint(step["limit"], 32)
    elif kind == "switch":
        require(len(array(step["cases"])) <= 32, "too many switch arms")
        labels = set()
        for arm in step["cases"]:
            require(len(array(arm)) == 3, "invalid switch arm")
            label, operation, immediate = arm
            uint(label)
            require(label not in labels, "duplicate switch label")
            labels.add(label)
            op(operation)
            uint(immediate)
        require(len(array(step["default"])) == 2, "invalid switch default")
        operation, immediate = step["default"]
        op(operation)
        uint(immediate)
    elif kind in ("load", "store"):
        require(buffers is not None, "missing buffer bounds")
        uint(step["index"], buffers["input_len" if kind == "load" else "output_len"] - 1)
    elif kind == "save":
        uint(step["slot"], 3)
    elif kind == "narrow":
        require(uint(step["bits"]) in (8, 16, 32) and type(step["signed"]) is bool,
                "invalid narrow operation")


def specification(value):
    """Validate the exact serde_json specification, without private case inputs."""
    obj(value)
    observed = "case_schema" in value
    fixed = {"schema": 1, "word_bits": 64, "arithmetic": "wrapping", "shift_mask": 63,
             "final_rule": OBSERVED_RULE if observed else SCALAR_RULE}
    if observed:
        fixed.update(OBSERVED_FIELDS)
    require(set(value) - {"buffers"} == set(fixed) | {"steps"}, "invalid specification fields")
    require(all(type(value[k]) is type(v) and value[k] == v for k, v in fixed.items()),
            "invalid specification rules")
    buffers = None
    if "buffers" in value:
        buffers = obj(value["buffers"])
        require(set(buffers) == set(BUFFER_FIELDS) | {"input_len", "output_len"}, "invalid buffer fields")
        require(all(buffers[k] == v for k, v in BUFFER_FIELDS.items()), "invalid buffer rules")
        uint(buffers["input_len"], 16)
        uint(buffers["output_len"], 16)
    require(len(array(value["steps"])) <= 256, "too many steps")
    for step in value["steps"]:
        validate_step(step, observed, buffers)
    return value


def encode_spec(spec):
    def encode_step(step):
        encoded = dict(step)
        if "operand" in step:
            operand = step["operand"]
            encoded["operand"] = ({"kind": "saved", "slot": operand["saved"]}
                                  if isinstance(operand, dict) else {"kind": operand})
        if step["kind"] == "switch":
            encoded["cases"] = [dict(zip(("label", "op", "immediate"), arm)) for arm in step["cases"]]
            encoded["default"] = dict(zip(("op", "immediate"), step["default"]))
        return encoded

    return {**spec, "steps": [encode_step(step) for step in spec["steps"]]}


def decode_spec(encoded):
    """Recover the canonical object from an Arrow or Datasets row."""
    spec = {k: v for k, v in encoded.items() if v is not None}
    steps = []
    for value in spec["steps"]:
        step = {k: v for k, v in value.items() if v is not None}
        if "operand" in step:
            operand = step["operand"]
            step["operand"] = {"saved": operand["slot"]} if operand["kind"] == "saved" else operand["kind"]
        if step["kind"] == "switch":
            step["cases"] = [[arm[k] for k in ("label", "op", "immediate")] for arm in step["cases"]]
            step["default"] = [step["default"][k] for k in ("op", "immediate")]
        steps.append(step)
    return specification({**spec, "steps": steps})


def group_definition(spec):
    kinds, ops = set(), set()
    for step in spec["steps"]:
        kinds.add(step["kind"])
        for key in ("op", "then_op", "else_op", "condition"):
            if key in step:
                ops.add(f'{key}:"{step[key]}"')
        if step["kind"] == "switch":
            ops.update(f'switch_arm_op:"{op}"' for _, op, _ in step["cases"])
            ops.add(f'switch_default_op:"{step["default"][0]}"')
    group = {"kinds": sorted(kinds), "operations": sorted(ops)}
    if "buffers" in spec:
        group["buffered"] = True
    return canonical(group).decode()


def rust_op(op, rhs, wide=False):
    if wide:
        left, right = "(x as u128)", f"(({rhs}) as u128)"
        signed, signed_right = "((x as i64) as i128)", f"((({rhs}) as i64) as i128)"
        widened = {
            "add": f"{left}.wrapping_add({right}) as u64", "sub": f"{left}.wrapping_sub({right}) as u64",
            "mul": f"{left}.wrapping_mul({right}) as u64", "xor": f"({left} ^ {right}) as u64",
            "and": f"({left} & {right}) as u64", "or": f"({left} | {right}) as u64",
            "shl": f"({left} << (({rhs}) & 63)) as u64", "shr": f"({left} >> (({rhs}) & 63)) as u64",
            "signed_shr": f"({signed} >> (({rhs}) & 63)) as u64",
            "rotate_left": f"{{ let shift = ({rhs}) & 63; (({left} << shift) | ({left} >> (64 - shift))) as u64 }}",
            "unsigned_min": f"{left}.min({right}) as u64", "unsigned_max": f"{left}.max({right}) as u64",
            "signed_min": f"{signed}.min({signed_right}) as u64", "signed_max": f"{signed}.max({signed_right}) as u64",
            "leading_zeros": f"u64::from({left}.leading_zeros() - 64)",
            "trailing_zeros": f"u64::from(({left} | (1u128 << 64)).trailing_zeros())",
            "pop_count": f"u64::from({left}.count_ones())", "byte_swap": f"({left}.swap_bytes() >> 64) as u64",
        }
        if op in widened:
            return widened[op]
    if op in {"add", "sub", "mul"}:
        return f"x.wrapping_{op}({rhs})"
    if op in {"xor", "and", "or"}:
        return f"x {{symbol}} ({rhs})".format(symbol={"xor": "^", "and": "&", "or": "|"}[op])
    if op in {"shl", "shr", "rotate_left"}:
        method = op if op == "rotate_left" else f"wrapping_{op}"
        return f"x.{method}((({rhs}) & 63) as u32)"
    if op == "signed_shr":
        return f"(x as i64).wrapping_shr((({rhs}) & 63) as u32) as u64"
    if op.endswith(("_div", "_rem")):
        symbol = "/" if op.endswith("_div") else "%"
        if op.startswith("unsigned"):
            return f"match {rhs} {{ 0 => x, divisor => x {symbol} divisor }}"
        return (f"match (x as i64, ({rhs}) as i64) {{ (_, 0) | (i64::MIN, -1) => x, "
                f"(left, right) => (left {symbol} right) as u64 }}")
    if op.endswith(("_min", "_max")):
        method = op[-3:]
        return (f"x.{method}({rhs})" if op.startswith("unsigned") else
                f"(x as i64).{method}(({rhs}) as i64) as u64")
    return {"leading_zeros": "u64::from(x.leading_zeros())", "trailing_zeros": "u64::from(x.trailing_zeros())",
            "pop_count": "u64::from(x.count_ones())", "byte_swap": "x.swap_bytes()"}[op]


def rust_narrow(op, bits, signed, rhs):
    u, i = f"u{bits}", f"i{bits}"
    if op.endswith(("_div", "_rem")):
        symbol = "/" if op.endswith("_div") else "%"
        if op.startswith("unsigned"):
            value = f"match r {{ 0 => n, divisor => n {symbol} divisor }}"
        else:
            value = (f"match (n as {i}, r as {i}) {{ (_, 0) | ({i}::MIN, -1) => n, "
                     f"(left, right) => (left {symbol} right) as {u} }}")
    else:
        value = {
            "add": "n.wrapping_add(r)", "sub": "n.wrapping_sub(r)", "mul": "n.wrapping_mul(r)",
            "xor": "n ^ r", "and": "n & r", "or": "n | r", "shl": "n.wrapping_shl(u32::from(r))",
            "shr": "n.wrapping_shr(u32::from(r))", "rotate_left": "n.rotate_left(u32::from(r))",
            "signed_shr": f"(n as {i}).wrapping_shr(u32::from(r)) as {u}",
            "unsigned_min": "n.min(r)", "unsigned_max": "n.max(r)",
            "signed_min": f"(n as {i}).min(r as {i}) as {u}", "signed_max": f"(n as {i}).max(r as {i}) as {u}",
            "leading_zeros": f"n.leading_zeros() as {u}", "trailing_zeros": f"n.trailing_zeros() as {u}",
            "pop_count": f"n.count_ones() as {u}", "byte_swap": "n.swap_bytes()",
        }[op]
    extend = f"value as {i} as u64" if signed else "value as u64"
    return f"{{ let n = x as {u}; let r = ({rhs}) as {u}; let value: {u} = {value}; {extend} }}"


def rust_source(spec):
    """Mirror Case::to_rust_probe. Reject extra text even if its digest was updated."""
    observed = "case_schema" in spec
    buffered = "buffers" in spec
    safety = "unsafe " if buffered else ""
    parameters = ", input: *const u64, output: *mut u64" if buffered else ""
    lines = ["#[inline(never)]"]
    if observed:
        lines.append("#[allow(unused)]")
    lines.append(f'pub {safety}extern "C" fn candidate(mut x: u64, y: u64{parameters}) -> u64 {{')
    if buffered:
        lines.extend(f"    unsafe {{ *output.add({i}) = 0; }}" for i in range(spec["buffers"]["output_len"]))
    if observed:
        lines.extend(["    let first = x;", "    let mut h = 0u64;"])
        lines.extend(f"    let mut s{i} = 0u64;" for i in range(4))
    for step in spec["steps"]:
        kind = step["kind"]
        rhs = None
        if "immediate" in step:
            immediate = step["immediate"]
            operand = step.get("operand", "mixed")
            rhs = (f's{operand["saved"]}' if isinstance(operand, dict) else
                   {"mixed": f"y ^ {immediate}u64", "constant": f"{immediate}u64",
                    "input": "y", "first": "first"}[operand])
        if kind == "scalar":
            lines.append(f'    x = {rust_op(step["op"], rhs, step.get("wide", False))};')
        elif kind == "branch":
            pivot, mask = step["pivot"], step.get("mask", MAX_WORD)
            compare = {"equal": f"x == (y ^ {pivot}u64)", "unsigned_less": f"x < (y ^ {pivot}u64)",
                       "signed_less": f"(x as i64) < ((y ^ {pivot}u64) as i64)"}[step["condition"]]
            if mask != MAX_WORD:
                compare = f"(x & {mask}u64) == ((y ^ {pivot}u64) & {mask}u64)"
            yes, no = rust_op(step["then_op"], rhs), rust_op(step["else_op"], rhs)
            lines.append(f"    x = std::hint::select_unpredictable({compare}, {yes}, {no});" if step.get("select")
                         else f"    x = if {compare} {{ {yes} }} else {{ {no} }};")
        elif kind == "switch":
            lines.append("    x = match x {")
            for label, op, immediate in step["cases"]:
                lines.append(f"        {label}u64 => {rust_op(op, f'y ^ {immediate}u64')},")
            op, immediate = step["default"]
            lines.extend([f"        _ => {rust_op(op, f'y ^ {immediate}u64')},", "    };"])
        elif kind == "loop":
            lines.extend([f'    for index in 0u64..(y % {step["limit"] + 1}u64) {{',
                          f'        x = {rust_op(step["op"], rhs + " ^ index")};', "    }"])
        elif kind == "narrow":
            lines.append(f'    x = {rust_narrow(step["op"], step["bits"], step["signed"], rhs)};')
        elif kind == "save":
            lines.append(f'    s{step["slot"]} = x;')
        elif kind == "load":
            lines.append(f'    x = unsafe {{ *input.add({step["index"]}) }};')
        elif kind == "store":
            lines.append(f'    unsafe {{ *output.add({step["index"]}) = x; }}')
        if observed:
            lines.append("    h = h.rotate_left(7) ^ x;")
    lines.extend([("    h" if observed else "    x") + " ^ y.rotate_left(17)", "}", ""])
    return "\n".join(lines)

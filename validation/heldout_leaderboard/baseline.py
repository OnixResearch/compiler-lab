"""Lower Case steps to a native C entry and project admitted image size."""

import hashlib
from pathlib import Path
import re
import subprocess


_TARGETS = {
    "aarch64-apple-darwin": ("apple_aarch64", "_candidate"),
    "aarch64-unknown-linux-gnu": ("system_v", "candidate"),
}
# The native runner maps final.bin at this address, with entry at byte zero.
_CODE_ADDRESS = 0x70_0000_0000
_U64_MAX = (1 << 64) - 1
_SCHEMA_1_OPS = {
    "add", "sub", "mul", "xor", "and", "or", "shl", "shr", "signed_shr", "rotate_left",
}
_BINARY = {"add": "+", "sub": "-", "mul": "*", "xor": "^", "and": "&", "or": "|"}
_FIELDS = {
    "scalar": ({"op", "immediate"}, {"operand", "wide"}),
    "branch": ({"condition", "pivot", "then_op", "else_op", "immediate"},
               {"operand", "mask", "select"}),
    "loop": ({"op", "immediate", "limit"}, {"operand"}),
    "switch": ({"cases", "default"}, set()),
    "load": ({"index"}, set()),
    "store": ({"index"}, set()),
    "save": ({"slot"}, set()),
    "narrow": ({"bits", "signed", "op", "immediate"}, {"operand"}),
}

# Unsigned arithmetic also defines signed edge cases without C signed overflow.
_C = """typedef __UINT64_TYPE__ u64;

static inline u64 rotl(u64 x, u64 r, unsigned bits) {
    u64 s = r & (bits - 1);
    return s ? (x << s) | (x >> (bits - s)) : x;
}
static inline u64 sx(u64 x, u64 sign) { return (x ^ sign) - sign; }
static inline u64 ashr(u64 x, u64 s) {
    return (x >> s) | ((0ULL - (x >> 63)) & ~(~0ULL >> s));
}
static inline int slt(u64 x, u64 r) {
    return (x ^ (1ULL << 63)) < (r ^ (1ULL << 63));
}
static inline u64 mag(u64 x) { return x >> 63 ? 0ULL - x : x; }
static inline u64 sdivrem(u64 x, u64 r, u64 min, int rem) {
    if (!r || (x == min && r == ~0ULL)) return x;
    u64 v = rem ? mag(x) % mag(r) : mag(x) / mag(r);
    return (rem ? x : x ^ r) >> 63 ? 0ULL - v : v;
}
static inline u64 clz(u64 x) { return x ? __builtin_clzll(x) : 64; }
static inline u64 ctz(u64 x) { return x ? __builtin_ctzll(x) : 64; }

"""


def _uint(value, maximum=_U64_MAX):
    if type(value) is not int or not 0 <= value <= maximum:
        raise ValueError("Invalid Case integer")
    return value


def _boolean(value):
    if type(value) is not bool:
        raise ValueError("Invalid Case boolean")
    return value


def _literal(value):
    return f"{_uint(value)}ULL"


def _operand(value, immediate, schema):
    literal = _literal(immediate)
    if value == "mixed":
        return f"(y ^ {literal})"
    if schema == 2:
        if value == "constant":
            return literal
        if value == "input":
            return "y"
        if value == "first":
            return "first"
        if isinstance(value, dict) and value.keys() == {"saved"}:
            return f"s{_uint(value['saved'], 3)}"
    raise ValueError("Unsupported Case operand")


def _op(op, x, r, schema, bits=64):
    if not isinstance(op, str) or (schema == 1 and op not in _SCHEMA_1_OPS):
        raise ValueError("Unsupported Case operation")
    if op in _BINARY:
        return f"({x} {_BINARY[op]} {r})"
    shift = f"({r} & {bits - 1}ULL)"
    sign = _literal(1 << (bits - 1))
    left, right = (x, r) if bits == 64 else (f"sx({x}, {sign})", f"sx({r}, {sign})")
    if op in ("shl", "shr"):
        return f"({x} {'<<' if op == 'shl' else '>>'} {shift})"
    if op == "signed_shr":
        return f"ashr({left}, {shift})"
    if op == "rotate_left":
        return f"rotl({x}, {r}, {bits})"
    if op in ("unsigned_div", "unsigned_rem"):
        return f"({r} ? {x} {'/' if op == 'unsigned_div' else '%'} {r} : {x})"
    if op in ("signed_div", "signed_rem"):
        return f"sdivrem({left}, {right}, (0ULL - {sign}), {int(op == 'signed_rem')})"
    if op in ("unsigned_min", "unsigned_max", "signed_min", "signed_max"):
        less = f"slt({left}, {right})" if op.startswith("signed_") else f"{x} < {r}"
        low, high = (x, r) if op.endswith("_min") else (r, x)
        return f"({less} ? {low} : {high})"
    if op == "leading_zeros":
        return f"(clz({x}) - {64 - bits}ULL)"
    if op == "trailing_zeros":
        return f"ctz({x})" if bits == 64 else f"ctz({x} | (1ULL << {bits}))"
    if op == "pop_count":
        return f"__builtin_popcountll({x})"
    if op == "byte_swap":
        return f"(__builtin_bswap64({x}) >> {64 - bits})"
    raise ValueError("Unsupported Case operation")


def _step(step, schema, in_len, out_len):
    kind = step.get("kind") if isinstance(step, dict) else None
    if not isinstance(kind, str) or kind not in _FIELDS:
        raise ValueError("Unsupported Case step")
    required, optional = _FIELDS[kind]
    if not required <= step.keys() - {"kind"} <= required | optional:
        raise ValueError("Invalid Case step fields")

    if kind in ("load", "store"):
        index = _uint(step["index"], (in_len if kind == "load" else out_len) - 1)
        return f"x = input[{index}];" if kind == "load" else f"output[{index}] = x;"
    if kind == "switch":
        cases, default = step["cases"], step["default"]
        if not isinstance(cases, list) or len(cases) > 32 or not _tuple(default, 2):
            raise ValueError("Invalid Case switch")
        arms, labels = ["switch (x) {"], set()
        for arm in cases:
            if not _tuple(arm, 3):
                raise ValueError("Invalid Case switch arm")
            label, op, imm = arm
            label = _literal(label)
            if label in labels:
                raise ValueError("Duplicate Case switch label")
            labels.add(label)
            value = _op(op, "x", _operand("mixed", imm, schema), schema)
            arms.append(f"case {label}: x = {value}; break;")
        value = _op(default[0], "x", _operand("mixed", default[1], schema), schema)
        return "\n    ".join([*arms, f"default: x = {value}; break;", "}"])
    if kind in ("save", "narrow") and schema != 2:
        raise ValueError("Case step requires schema 2")
    if kind == "save":
        return f"s{_uint(step['slot'], 3)} = x;"

    rhs = _operand(step.get("operand", "mixed"), step["immediate"], schema)
    if kind == "scalar":
        # The wide hint preserves the 64-bit result, as in Case::to_c_family.
        if _boolean(step.get("wide", False)) and schema == 1:
            raise ValueError("Case wide hint requires schema 2")
        return f"x = {_op(step['op'], 'x', rhs, schema)};"
    if kind == "loop":
        count = _uint(step["limit"], 32) + 1
        value = _op(step["op"], "x", f"({rhs} ^ i)", schema)
        return f"for (u64 i = 0; i < y % {count}ULL; ++i) x = {value};"
    if kind == "narrow":
        bits = _uint(step["bits"], 32)
        if bits not in (8, 16, 32):
            raise ValueError("Unsupported Case narrow width")
        mask = _literal((1 << bits) - 1)
        value = _op(step["op"], "n", "r", schema, bits)
        result = f"sx(v, {_literal(1 << (bits - 1))})" if _boolean(step["signed"]) else "v"
        return (f"{{ u64 n = x & {mask}, r = {rhs} & {mask}; "
                f"u64 v = ({value}) & {mask}; x = {result}; }}")

    mask = _uint(step.get("mask", _U64_MAX))
    select = _boolean(step.get("select", False))
    condition = step["condition"]
    compare = f"(y ^ {_literal(step['pivot'])})"
    if (schema == 1 and (mask != _U64_MAX or select)) or (mask != _U64_MAX and condition != "equal"):
        raise ValueError("Unsupported Case branch mask or select")
    if condition == "equal":
        test = f"(x & {mask}ULL) == ({compare} & {mask}ULL)"
    elif condition == "unsigned_less":
        test = f"x < {compare}"
    elif condition == "signed_less":
        test = f"slt(x, {compare})"
    else:
        raise ValueError("Unsupported Case branch condition")
    yes = _op(step["then_op"], "x", rhs, schema)
    no = _op(step["else_op"], "x", rhs, schema)
    if select:
        return f"{{ u64 yes = {yes}, no = {no}; x = ({test}) ? yes : no; }}"
    return f"if ({test}) {{ x = {yes}; }} else {{ x = {no}; }}"


def _tuple(value, length):
    return isinstance(value, (tuple, list)) and len(value) == length


def source(case: dict) -> bytes:
    """Emit one C entry. Input values, seed and proof contract are not code."""
    if not isinstance(case, dict) or case.keys() - {
        "schema", "seed", "inputs", "steps", "buffers", "contract",
    }:
        raise ValueError("Unsupported Case fields")
    schema = _uint(case.get("schema"), 2)
    if schema == 0:
        raise ValueError("Unsupported Case schema")
    steps = case.get("steps")
    if not isinstance(steps, list) or len(steps) > 256:
        raise ValueError("Invalid Case steps")
    buffers = case.get("buffers")
    in_len = out_len = 0
    params = "u64 x, u64 y"
    if buffers is not None:
        if (not isinstance(buffers, dict) or buffers.keys() != {"input", "output_len"}
                or not isinstance(buffers["input"], list)):
            raise ValueError("Invalid Case buffers")
        in_len = _uint(len(buffers["input"]), 16)
        out_len = _uint(buffers["output_len"], 16)
        params += ", const u64 *input, u64 *output"
    lines = [f"u64 candidate({params}) {{"]
    lines.extend(f"    output[{i}] = 0;" for i in range(out_len))
    if schema == 2:
        lines.append("    const u64 first = x;")
        lines.append("    u64 h = 0, s0 = 0, s1 = 0, s2 = 0, s3 = 0;")
    for step in steps:
        lines.append("    " + _step(step, schema, in_len, out_len))
        if schema == 2:
            lines.append("    h = rotl(h, 7, 64) ^ x;")
    lines.extend([f"    return {'h' if schema == 2 else 'x'} ^ rotl(y, 17, 64);", "}", ""])
    return (_C + "\n".join(lines)).encode("ascii")


# Only single-token tuning options and exact repeats of the fixed policy flags.
# Reject driver forwarding, response files, includes and extra inputs.
_FIXED = ("-O2", "-ffreestanding", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables")
_TUNING = re.compile(r"-m(?:cpu|arch|tune)=[A-Za-z0-9_.+-]+")


def assemble(source_bytes: bytes, clang: Path, target: str, flags: list[str],
             timeout_seconds: int) -> bytes:
    """Compile only the supplied C translation unit to assembly."""
    if target not in _TARGETS:
        raise ValueError("Unsupported baseline target")
    if any(not isinstance(flag, str) or (flag not in _FIXED and not _TUNING.fullmatch(flag))
           for flag in flags):
        raise ValueError("Unsupported baseline compiler flag")
    try:
        version = subprocess.run([str(clang), "--version"], capture_output=True, timeout=timeout_seconds,
                                 env={"LC_ALL": "C"}, check=False)
        if version.returncode or not re.search(rb"\bclang version [0-9]", version.stdout):
            raise ValueError("Baseline executable does not identify as Clang")
        result = subprocess.run(
            [str(clang), "--no-default-config", "-target", target, *flags, *_FIXED,
             "-S", "-x", "c", "-", "-o", "-"],
            input=source_bytes, capture_output=True, timeout=timeout_seconds,
            env={"LC_ALL": "C"}, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        raise ValueError("Clang baseline compilation unavailable") from None
    if result.returncode or not result.stdout:
        raise ValueError("Clang baseline compilation failed")
    return result.stdout


def image(report: dict, inspection: dict, artifact: dict, final: bytes, *,
          target: str, abi: str) -> dict:
    """Project the complete native text span. The caller checks replay correctness."""
    if not all(isinstance(value, dict) for value in (report, inspection, artifact)):
        raise ValueError("Invalid native image evidence")
    identity = _TARGETS.get(target)
    if identity is None or abi != identity[0]:
        raise ValueError("Unsupported native image target or ABI")
    entry = identity[1]
    size = len(final)
    sha = hashlib.sha256(final).hexdigest()
    if not 0 < size <= 1024 * 1024 or size % 4:
        raise ValueError("Invalid native image size")
    if (report.get("bytes_sha256") != sha or type(report.get("artifact_size")) is not int
            or report["artifact_size"] != size):
        raise ValueError("Native image differs from report")
    if (inspection.get("admitted") is not True or inspection.get("entry_at_start") is not True
            or inspection.get("entry") != entry or inspection.get("extra_data") is not False
            or type(inspection.get("relocation_count")) is not int
            or inspection["relocation_count"] != 0):
        raise ValueError("Native image inspection did not admit the entry")
    sections = inspection.get("sections")
    if not isinstance(sections, list):
        raise ValueError("Missing native image sections")
    text = []
    for section in sections:
        if (not isinstance(section, dict) or section.get("relocations") != []
                or type(section.get("size")) is not int or section["size"] < 0):
            raise ValueError("Invalid native image section or relocation")
        if section["size"]:
            if section.get("kind") == "Text":
                text.append(section)
            elif section.get("kind") not in ("Debug", "Metadata", "OtherString", "Linker"):
                raise ValueError("Native image has separate runtime data")
    if len(text) != 1 or text[0]["size"] != size or type(text[0].get("address")) is not int:
        raise ValueError("Native image does not cover one complete text section")
    symbols = inspection.get("symbols")
    if not isinstance(symbols, list) or any(
        not isinstance(symbol, dict) or symbol.get("undefined") is not False for symbol in symbols
    ):
        raise ValueError("Native image has external symbols or missing symbol evidence")
    entries = [symbol for symbol in symbols if symbol.get("name") == entry]
    if (len(entries) != 1 or type(entries[0].get("address")) is not int
            or entries[0]["address"] != text[0]["address"]
            or not isinstance(entries[0].get("section"), str)
            or not re.fullmatch(r"Section\(SectionIndex\([0-9]+\)\)", entries[0]["section"])):
        raise ValueError("Native image entry differs from text start")
    data = artifact.get("bytes")
    if (artifact.get("target") != target or artifact.get("call_convention") != abi
            or type(artifact.get("code_address")) is not int or artifact["code_address"] != _CODE_ADDRESS
            or not isinstance(data, list) or len(data) != size
            or any(type(value) is not int or value != byte for value, byte in zip(data, final))):
        raise ValueError("Native artifact bytes, entry or ABI differ")
    return {"sha256": sha, "bytes": size}

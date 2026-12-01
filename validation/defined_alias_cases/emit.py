"""Render validated cases as native byte kernels and harnesses."""

from pathlib import Path

from .cases import DIRECTED, fixed_cases, validate

LANE = Path(__file__).resolve().parent
LANGUAGES = ("c", "rust")


def load(language, view, offset, width):
    if language == "c":
        return " | ".join(f"((uint64_t){view}[{offset + i}] << {8 * i})" for i in range(width))
    return " | ".join(f"(u64::from({view}.add({offset + i}).read()) << {8 * i})" for i in range(width))


def store(language, view, offset, width):
    for i in range(width):
        if language == "c":
            yield f"{view}[{offset + i}] = (unsigned char)(acc >> {8 * i});"
        else:
            yield f"{view}.add({offset + i}).write((acc >> {8 * i}) as u8);"


def kernel_source(case, language, *, stale=False):
    validate(case)
    if language not in LANGUAGES:
        raise ValueError("unsupported kernel language")
    if stale and case != fixed_cases()[DIRECTED]:
        raise ValueError("stale-load control requires the fixed overlap witness")
    instructions = case["instructions"]
    body = []
    if stale:
        # Read early without changing the accumulator used by the store.
        early = instructions[1]
        read = load(language, early["view"], early["offset"], early["width"])
        declaration = "const uint64_t" if language == "c" else "let"
        body.append(f"{declaration} stale = {read};")
        instructions = instructions[:1]
    for insn in instructions:
        op = insn["op"]
        if op == "xor":
            literal = f"0x{insn['value']:016x}"
            value = f"UINT64_C({literal})" if language == "c" else literal + "u64"
            body.append(f"acc ^= {value};")
        else:
            region = (insn["view"], insn["offset"], insn["width"])
            if op == "load":
                body.append(f"acc = {load(language, *region)};")
            else:
                body.extend(store(language, *region))
    result = "stale" if stale else "acc"
    if language == "c":
        body.append(f"return {result};")
        return (
            '#include <limits.h>\n#include <stdint.h>\n\n'
            '_Static_assert(CHAR_BIT == 8, "eight-bit bytes required");\n\n'
            'uint64_t alias_kernel(unsigned char *a, unsigned char *b, uint64_t acc) {\n'
            + "".join(f"    {line}\n" for line in body) + "}\n"
        )
    body.append(result)
    return (
        '// SAFETY: All fixed byte offsets must be in the live allocation of the two pointers.\n'
        '#[no_mangle]\n'
        'pub unsafe extern "C" fn alias_kernel(a: *mut u8, b: *mut u8, mut acc: u64) -> u64 {\n'
        '    unsafe {\n' + "".join(f"        {line}\n" for line in body) + "    }\n}\n"
    )


def harness_source(case, language, *, guard=False):
    validate(case)
    a, b = (case["views"][name]["base"] for name in ("a", "b"))
    image = bytes.fromhex(case["initial"])
    literals = ", ".join(f"0x{byte:02x}" for byte in image)
    if language == "c":
        prelude = (f"#define INITIAL {{{literals}}}\n#define A_BASE {a}\n#define B_BASE {b}\n"
                   f"#define GUARD_CONTROL {int(guard)}\n\n")
        return prelude + (LANE / "harness.c").read_text(encoding="ascii")
    if language == "rust" and not guard:
        prelude = (f"const INITIAL: [u8; {len(image)}] = [{literals}];\n"
                   f"const A_BASE: usize = {a};\nconst B_BASE: usize = {b};\n\n")
        return prelude + (LANE / "harness.rs").read_text(encoding="ascii")
    raise ValueError("unsupported harness variant")

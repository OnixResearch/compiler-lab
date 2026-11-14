"""Define a finite RV64I plus Zbb decode contract, independent of the RTL.

The encoding source is riscv/riscv-opcodes at revision
f24ac23ec9fa947011781a09cd6fd25a7c36dc45. The retained rv_zbb and
rv64_zbb files define the legal neighbors as well as the seven target operations.
This oracle accepts only the target operations and explicit illegal controls.
It rejects other words instead of classifying legal neighbors as illegal.
"""

MASK64 = (1 << 64) - 1
SIGN64 = 1 << 63

# rv_zbb lines 7 through 10 fix funct7, funct3, and the OP opcode.
_BINARY_MASK = 0xFE00707F
_BINARY_ENCODINGS = {
    0x0A004033: "min",
    0x0A005033: "minu",
    0x0A006033: "max",
    0x0A007033: "maxu",
}

# rv_zbb lines 4 through 6 fix all twelve immediate bits and funct3.
_UNARY_MASK = 0xFFF0707F
_UNARY_ENCODINGS = {
    0x60001013: "clz",
    0x60101013: "ctz",
    0x60201013: "cpop",
}


def _signed(value):
    return value - (1 << 64) if value & SIGN64 else value


def _result(operation, a, b):
    if operation == "min":
        return a if _signed(a) < _signed(b) else b
    if operation == "minu":
        return min(a, b)
    if operation == "max":
        return a if _signed(a) > _signed(b) else b
    if operation == "maxu":
        return max(a, b)
    if operation == "clz":
        return 64 - a.bit_length()
    if operation == "ctz":
        return 64 if a == 0 else (a & -a).bit_length() - 1
    if operation == "cpop":
        return a.bit_count()
    raise ValueError(f"Unknown target operation: {operation}")


def _illegal_control(instruction):
    opcode = instruction & 0x7F
    funct3 = (instruction >> 12) & 7
    funct7 = instruction >> 25
    immediate = instruction >> 20

    # These funct3 values have no RV64I plus Zbb operation with funct7=5.
    if opcode == 0x33 and funct7 == 5 and funct3 in (0, 1, 2, 3):
        return True
    # One changed funct7 bit must not select a minimum or maximum operation.
    if opcode == 0x33 and funct7 == 7 and funct3 in (4, 5, 6, 7):
        return True
    # Zbb has no word-width minimum or maximum instructions.
    if opcode == 0x3B and funct7 == 5 and funct3 in (4, 5, 6, 7):
        return True
    # SEXT.B and SEXT.H at 0x604 and 0x605 are legal and absent here.
    # Other funct3 values can select legal base or rotate instructions.
    if opcode == 0x13 and funct3 == 1:
        return immediate in (
            0x603,
            0x606,
            0x607,
            0x400,
            0x401,
            0x402,
            0x300,
            0x301,
            0x302,
            0x700,
            0x701,
            0x702,
        )
    return False


def expected(case):
    """Return the decode fields and mathematical result for one corpus case.

    Operand strings denote the 64-bit ALU input values, not register state.
    Register fields come from the instruction, including unary selector bits.
    Raise ValueError for words outside this finite contract.
    """
    instruction = int(case["instruction"], 16)
    a = int(case["a"], 16)
    b = int(case["b"], 16)
    if not 0 <= instruction <= 0xFFFFFFFF:
        raise ValueError("The instruction must contain exactly one 32-bit word")
    if not 0 <= a <= MASK64 or not 0 <= b <= MASK64:
        raise ValueError("The operands must fit unsigned 64-bit values")

    operation = _BINARY_ENCODINGS.get(instruction & _BINARY_MASK)
    if operation is None:
        operation = _UNARY_ENCODINGS.get(instruction & _UNARY_MASK)
    if operation is not None:
        use_imm = int((instruction & 0x7F) == 0x13)
        immediate = instruction >> 20 if use_imm else 0
        if immediate & 0x800:
            immediate -= 1 << 12
        return {
            "legal": True,
            "uop_class": "zbb",
            "operation": operation,
            "result": f"{_result(operation, a, b):016x}",
            "rd": (instruction >> 7) & 31,
            "rs1": (instruction >> 15) & 31,
            "rs2": (instruction >> 20) & 31,
            "use_imm": use_imm,
            "imm": f"{immediate & MASK64:016x}",
        }
    if _illegal_control(instruction):
        return {"legal": False, "uop_class": "system", "exc_cause": 2, "rd": 0}
    raise ValueError(f"Instruction outside the finite contract: 0x{instruction:08x}")

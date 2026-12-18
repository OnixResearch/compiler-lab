"""Independent wide-integer reference for the frozen arithmetic profile."""

from .model import ModelError, validate_contract

SENTINEL = 0xDEADBEEF
U32_MAX = (1 << 32) - 1


def _words(value, size, name):
    if type(value) not in (list, tuple) or len(value) != size:
        raise ModelError("invalid", f"{name} must contain exactly {size} physical words")
    if any(type(word) is not int or not 0 <= word <= U32_MAX for word in value):
        raise ModelError("invalid", f"{name} words must be unsigned 32-bit integers")


def expected(contract, a, b):
    """Return physical C after wide products, complete sums, and reduction."""
    lengths = validate_contract(contract)
    _words(a, lengths["A"], "A")
    _words(b, lengths["B"], "B")
    result = [SENTINEL] * lengths["C"]
    for i in range(contract["m"]):
        for j in range(contract["n"]):
            total = 0
            for k in range(contract["k"]):
                total += a[i * contract["lda"] + k] * b[k * contract["ldb"] + j]
            result[i * contract["ldc"] + j] = total % (1 << 32)
    return result

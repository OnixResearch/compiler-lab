"""Define independent RV64 SRA and SRAW results for unsigned 64-bit inputs."""

MASK64 = (1 << 64) - 1
MASK32 = (1 << 32) - 1


def expected(operation: str, x: int, y: int) -> int:
    """Return an unsigned 64-bit result. Inputs must be unsigned 64-bit integers."""
    if operation == "sra":
        signed = x - (1 << 64) if x & (1 << 63) else x
        return (signed >> (y & 63)) & MASK64
    if operation == "sraw":
        word = x & MASK32
        signed = word - (1 << 32) if word & (1 << 31) else word
        return (signed >> (y & 31)) & MASK64
    raise ValueError(f"Unknown operation: {operation}")

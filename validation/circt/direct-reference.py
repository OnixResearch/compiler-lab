#!/usr/bin/env python3
"""Generate the direct signed-scale vectors."""

CASES = [(1024, 2), (0xFFFFFFFFFFFFFC00, 3), (7, 0)]
CASES += [(0x0123456789ABCDEF, shift) for shift in range(64)]


def main() -> None:
    for x, y in CASES:
        signed_x = x if x < 2**63 else x - 2**64
        expected = (signed_x >> (y & 63)) & (2**64 - 1)
        print(f"{x:016x} {y:016x} {expected:016x}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Define scalar contracts with arbitrary-precision integer arithmetic."""

from pathlib import Path
import sys

MODULUS = 2 ** 64


def signed_scale(x, y):
    signed = x if x < 2 ** 63 else x - MODULUS
    return (signed // (2 ** (y % 64))) % MODULUS


def mix64(x, y):
    value = (x + y) % MODULUS
    value = ((value ^ (value // (2 ** 30))) * 13787848793156543929) % MODULUS
    value = ((value ^ (value // (2 ** 27))) * 10723151780598845931) % MODULUS
    return value ^ (value // (2 ** 31))


CONTRACTS = {"signed-scale": signed_scale, "mix64": mix64}


def main():
    anchors = [
        ("signed-scale", 9223372036854775808, 1, 13835058055282163712),
        ("signed-scale", 18446744073709551615, 63, 18446744073709551615),
        ("signed-scale", 9223372036854775808, 64, 9223372036854775808),
        ("mix64", 0, 0, 0),
        ("mix64", 1, 0, 6238072747940578789),
        ("mix64", 18446744073709551615, 1, 0),
    ]
    for name, x, y, expected in anchors:
        if CONTRACTS[name](x, y) != expected:
            raise ValueError(f"Reference anchor differs: {name} {x} {y}")
    for line in Path(sys.argv[1]).read_text(encoding="ascii").splitlines():
        name, left, right = line.split()
        x, y = int(left), int(right)
        if not (0 <= x < MODULUS and 0 <= y < MODULUS):
            raise ValueError("Input word exceeds its width")
        print(CONTRACTS[name](x, y))


if __name__ == "__main__":
    main()

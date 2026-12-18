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


def slice_end(start, length):
    end = start + length
    if end >= MODULUS:
        return MODULUS - 1
    if end > (2 ** 63 - 1):
        return MODULUS - 2
    return end


def packed_fields(x, y):
    return ((x & (2 ** 32 - 1)) << 32) | (y & (2 ** 32 - 1))


def saturating_counter(x, y):
    return min(x + y, MODULUS - 1)


CONTRACTS = {"signed-scale": signed_scale, "mix64": mix64,
             "slice-range": slice_end, "packed-fields": packed_fields,
             "saturating-counter": saturating_counter}


def main():
    anchors = [
        ("signed-scale", 9223372036854775808, 1, 13835058055282163712),
        ("signed-scale", 18446744073709551615, 63, 18446744073709551615),
        ("signed-scale", 9223372036854775808, 64, 9223372036854775808),
        ("mix64", 0, 0, 0),
        ("mix64", 1, 0, 6238072747940578789),
        ("mix64", 18446744073709551615, 1, 0),
        ("slice-range", 0, 18446744073709551615, 18446744073709551614),
        ("slice-range", 1, 18446744073709551615, 18446744073709551615),
        ("slice-range", 0, 9223372036854775807, 9223372036854775807),
        ("slice-range", 9223372036854775807, 1, 18446744073709551614),
        ("packed-fields", 18446744073709551615, 0, 18446744069414584320),
        ("packed-fields", 1, 2, 4294967298),
        ("saturating-counter", 18446744073709551615, 1, 18446744073709551615),
        ("saturating-counter", 18446744073709551614, 1, 18446744073709551615),
        ("saturating-counter", 7, 9, 16),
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

"""Wire format for the native batch harness."""

import re

WORDS = 116
SENTINEL = 0x5AA51111AA552222
LEFT_GUARD = 0x1E57CAFE1E57CAFE
RIGHT_GUARD = 0xFEEDBA5EFEEDBA5E
HEX_WORD = re.compile(r"[0-9a-f]{16}")


def _uint64(n):
    return type(n) is int and 0 <= n < 1 << 64


def encode_inputs(pairs):
    rows = []
    for a, b in pairs:
        if not (_uint64(a) and _uint64(b)):
            raise ValueError("inputs must be unsigned 64-bit integers")
        rows.append(f"{a} {b}\n")
    if len(rows) != WORDS:
        raise ValueError("expected 116 input pairs")
    rows.extend(f"{prefix}\n" for prefix in range(WORDS + 1))
    return "".join(rows)


# r[impl vector_batches.prefix_words]
def compare_prefixes(text, expected):
    expected = tuple(expected)
    if len(expected) != WORDS or not all(_uint64(n) for n in expected):
        raise ValueError("expected 116 unsigned 64-bit model words")
    if SENTINEL in expected:
        raise ValueError("model word equals the suffix sentinel")

    # Validate the full stream before any word can supply a verdict.
    lines = text.split("\n")
    if len(lines) != WORDS + 2 or lines[-1] != "":
        return {"status": "incomplete"}
    rows = []
    for prefix, line in enumerate(lines[:-1]):
        label, *words = line.split(" ")
        if (label != str(prefix) or len(words) != WORDS + 2
                or not all(HEX_WORD.fullmatch(word) for word in words)):
            return {"status": "incomplete"}
        rows.append(words)

    counts = {"written_words": 0, "suffix_words": 0, "guard_words": 0}
    for prefix, words in enumerate(rows):
        for index, observed in enumerate(words, start=-1):
            if index == -1:
                region, value, count = "left-guard", LEFT_GUARD, "guard_words"
            elif index == WORDS:
                region, value, count = "right-guard", RIGHT_GUARD, "guard_words"
            elif index < prefix:
                region, value, count = "written", expected[index], "written_words"
            else:
                region, value, count = "suffix", SENTINEL, "suffix_words"
            if observed != f"{value:016x}":
                return {"status": "word-mismatch", "prefix": prefix, "index": index,
                        "region": region, "expected": f"{value:016x}", "observed": observed}
            counts[count] += 1
    return {"status": "pass", "prefixes": len(rows), **counts}

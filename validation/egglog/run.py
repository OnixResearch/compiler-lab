#!/usr/bin/env python3
"""Run the pinned egglog pilot over a small wrapping-u64 expression corpus.

The lane is opt-in. It reports unavailable when the pinned tool is absent.
"""

import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
EGGLOG = ROOT / ".tools/egglog/bin/egglog"
PIN = "d89bc58a"
MASK = (1 << 64) - 1

RULES = [
    "(rewrite (Add x (Num 0)) x)",
    "(rewrite (Sub x (Num 0)) x)",
    "(rewrite (Mul x (Num 1)) x)",
    "(rewrite (Xor x (Num 0)) x)",
    "(rewrite (Xor (Num 0) x) x)",
    "(rewrite (Xor x x) (Num 0))",
    "(rewrite (And x (Num -1)) x)",
    "(rewrite (Or x (Num 0)) x)",
    "(rewrite (Shl x (Num 0)) x)",
    "(rewrite (Shr x (Num 0)) x)",
    "(rewrite (Sub x x) (Num 0))",
]

CASES = {
    "xor_add": "(Add (Xor (Var \"a\") (Num 0)) (Var \"b\"))",
    "mul_xor": "(Xor (Mul (Var \"a\") (Num 1)) (Var \"b\"))",
    "and_or": "(Or (And (Var \"a\") (Num -1)) (Num 0))",
    "shift_add": "(Add (Shl (Var \"a\") (Num 0)) (Shr (Var \"b\") (Num 0)))",
    "self_sub_xor": "(Xor (Sub (Var \"a\") (Var \"a\")) (Var \"b\"))",
    "mul_only": "(Mul (Var \"b\") (Num 1))",
}
MUTANT_RULE = "(rewrite (And x (Num 1)) x)"
MUTANT_CASE = ("and_one", "(And (Var \"a\") (Num 1))")


def unavailable(reason):
    receipt = {"outcome": "unavailable", "detail": reason}
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def program(rules, cases, iterations):
    lines = ["(datatype Expr (Num i64) (Var String) "
             "(Add Expr Expr) (Sub Expr Expr) (Mul Expr Expr) "
             "(Xor Expr Expr) (And Expr Expr) (Or Expr Expr) "
             "(Shl Expr Expr) (Shr Expr Expr))"]
    lines.extend(rules)
    for name, body in cases.items():
        lines.append(f"(let ${name} {body})")
    lines.append(f"(run {iterations})")
    for name in cases:
        lines.append(f"(extract ${name})")
    return "\n".join(lines) + "\n"


def evaluate(term, a, b):
    tokens = term.replace("(", " ( ").replace(")", " ) ").split()
    position = 0

    def parse():
        nonlocal position
        token = tokens[position]
        position += 1
        if token != "(":
            raise ValueError(f"Unexpected token {token}")
        head = tokens[position]
        position += 1
        if head == "Num":
            literal = int(tokens[position])
            position += 2
            return ("num", literal & MASK)
        if head == "Var":
            name = tokens[position].strip('"')
            position += 2
            return ("var", name)
        left = parse()
        right = parse()
        while tokens[position] == ")":
            position += 1
            break
        return (head, left, right)

    def walk(node):
        head = node[0]
        if head == "num":
            return node[1]
        if head == "var":
            return a if node[1] == "a" else b
        left = walk(node[1])
        right = walk(node[2])
        if head == "Add":
            return (left + right) & MASK
        if head == "Sub":
            return (left - right) & MASK
        if head == "Mul":
            return (left * right) & MASK
        if head == "Xor":
            return left ^ right
        if head == "And":
            return left & right
        if head == "Or":
            return left | right
        if head == "Shl":
            return (left << right) & MASK if right < 64 else 0
        if head == "Shr":
            return (left >> right) if right < 64 else 0
        raise ValueError(f"Unknown operator {head}")

    return walk(parse())


def run_egglog(text):
    with tempfile.TemporaryDirectory(prefix="egglog-") as scratch:
        path = Path(scratch) / "pilot.egg"
        path.write_text(text)
        run = subprocess.run(
            [str(EGGLOG), str(path)], capture_output=True, text=True, timeout=600
        )
    terms = [line for line in run.stdout.splitlines() if line.startswith("(")]
    return run.returncode, terms, run.stderr


def main():
    if not EGGLOG.is_file():
        return unavailable("The pinned egglog binary is absent")
    version = subprocess.run(
        [str(EGGLOG), "--version"], capture_output=True, text=True, check=False
    ).stdout.strip()
    if PIN not in version:
        return unavailable(f"The egglog build changed: {version}")
    cases = dict(CASES)
    cases.update({MUTANT_CASE[0]: MUTANT_CASE[1]})
    code, terms, stderr = run_egglog(program(RULES, cases, 5))
    if code != 0 or len(terms) != len(cases):
        return unavailable(f"The egglog run failed: {stderr.strip()[:200]}")
    extracted = dict(zip(cases, terms))
    mutant_code, mutant_terms, mutant_stderr = run_egglog(
        program(RULES + [MUTANT_RULE], cases, 5)
    )
    if mutant_code != 0 or len(mutant_terms) != len(cases):
        return unavailable(f"The mutant run failed: {mutant_stderr.strip()[:200]}")
    mutant_extracted = dict(zip(cases, mutant_terms))
    inputs = [(0, 0), (1, 0), (MASK, 1), (1 << 63, (1 << 63) - 1),
              (123456789, 987654321)]
    generator = random.Random(7)
    inputs.extend((generator.getrandbits(64), generator.getrandbits(64)) for _ in range(20))
    comparisons = {}
    for name, body in cases.items():
        matches = 0
        for a, b in inputs:
            if evaluate(body, a, b) == evaluate(extracted[name], a, b):
                matches += 1
        comparisons[name] = {"matches": matches, "total": len(inputs)}
    sound = {name: entry for name, entry in comparisons.items() if name != MUTANT_CASE[0]}
    accepted = all(entry["matches"] == entry["total"] for entry in sound.values())
    mutant_matches = sum(
        1 for a, b in inputs
        if evaluate(MUTANT_CASE[1], a, b) == evaluate(mutant_extracted[MUTANT_CASE[0]], a, b)
    )
    mutant_rejected = mutant_matches < len(inputs)
    receipt = {
        "outcome": "pass" if accepted and mutant_rejected else "failed",
        "pin": {"binary": str(EGGLOG), "version": version},
        "rules": RULES,
        "iterations": 5,
        "cases": cases,
        "extracted": extracted,
        "inputs": len(inputs),
        "comparisons": comparisons,
        "mutant": {
            "rule": MUTANT_RULE,
            "case": MUTANT_CASE[0],
            "extracted": mutant_extracted[MUTANT_CASE[0]],
            "rejected": mutant_rejected,
            "matches": mutant_matches,
            "total": len(inputs),
        },
        "limit": "The pilot covers loop-free wrapping-u64 expressions. E-graph equality and extraction cost do not prove machine semantics. The all-input relation still needs #124.",
    }
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"],
                      "mutant_rejected": mutant_rejected}))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Rewrite a schema-1 scalar Case with egglog and replay the result.

The case uses only mixed scalar steps, so the final observation is the
same when an identity pair of steps cancels. The existing model and the
clif lane decide acceptance. The schema-2 per-step observation is out of
scope, because that checksum changes with the step count.
"""

import argparse
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
EGGLOG = ROOT / ".tools/egglog/bin/egglog"
COMPILER_LAB = ROOT / "target/debug/compiler-lab"
PIN = "d89bc58a"
RULES = [
    "(rewrite (Xor (Xor x v) v) x)",
    "(rewrite (Sub (Add x v) v) x)",
    "(rewrite (Add (Sub x v) v) x)",
]
WRONG_RULES = [
    '(rewrite (Xor (Xor x v) v) (Xor x (Xor (Var "y") (Num 1))))',
]
ITERATIONS = 5
MASK = (1 << 64) - 1
INPUTS = [
    [0, 0], [0, 1], [1, 0], [1, 1], [MASK, 0], [0, MASK],
    [MASK, MASK], [1 << 63, 1], [1, 1 << 63], [1 << 63, 1 << 63],
    [MASK >> 1, 3], [3, MASK >> 1], [123456789, 987654321],
    [0xDEADBEEF, 0xCAFEBABE], [1 << 32, 1 << 32], [MASK - 1, 2],
]
OPS = {"add": "Add", "sub": "Sub", "mul": "Mul", "xor": "Xor",
       "and": "And", "or": "Or"}


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def unavailable(reason, out):
    receipt = {"outcome": "unavailable", "detail": reason}
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def case(steps):
    return {
        "schema": 1,
        "seed": 7,
        "inputs": INPUTS,
        "steps": steps,
    }


def mixed_step(op="xor", immediate=0):
    return {"kind": "scalar", "op": op, "immediate": immediate, "operand": "mixed"}


def term_for(steps):
    """Build the accumulator expression for one mixed scalar chain."""
    tree = ("var", "x")
    for step in steps:
        if step["kind"] != "scalar" or step.get("operand", "mixed") != "mixed":
            raise ValueError("the bridge accepts mixed scalar steps only")
        operand = ("xor", ("var", "y"), ("num", step["immediate"]))
        tree = (step["op"], tree, operand)
    return tree


def egg_term(tree):
    if tree[0] == "var":
        return f'(Var "{tree[1]}")'
    if tree[0] == "num":
        return f"(Num {tree[1]})"
    head = {"add": "Add", "sub": "Sub", "mul": "Mul", "xor": "Xor",
            "and": "And", "or": "Or"}[tree[0]]
    return f"({head} {egg_term(tree[1])} {egg_term(tree[2])})"


def parse_sexpr(text):
    tokens = text.replace("(", " ( ").replace(")", " ) ").split()
    stack = [[]]
    for token in tokens:
        if token == "(":
            stack.append([])
        elif token == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(token)
    return stack[0][0]


def sexpr_tree(node):
    head = node[0]
    if head == "Var":
        return ("var", node[1].strip('"'))
    if head == "Num":
        return ("num", int(node[1]))
    operator = {"Add": "add", "Sub": "sub", "Mul": "mul", "Xor": "xor",
                "And": "and", "Or": "or"}[head]
    return (operator, sexpr_tree(node[1]), sexpr_tree(node[2]))


def render_term(tree):
    if tree[0] == "var":
        return tree[1]
    if tree[0] == "num":
        return str(tree[1])
    return f"({tree[0]} {render_term(tree[1])} {render_term(tree[2])})"


def linearize(tree):
    """Turn one left-nested mixed chain back into schema-1 scalar steps."""
    steps = []

    def step_for(op, operand):
        if operand[0] == "xor" and operand[1] == ("var", "y") and operand[2][0] == "num":
            return mixed_step(op, operand[2][1])
        raise ValueError("the extracted operand needs a schema-2 step")

    def walk(node):
        if node == ("var", "x"):
            return
        if node[0] not in OPS:
            raise ValueError(f"unknown term {node[0]}")
        walk(node[1])
        steps.append(step_for(node[0], node[2]))

    walk(tree)
    return steps


def run_egglog(egglog, tree, rules, timeout):
    program = "\n".join(
        [
            "(datatype Expr (Var String) (Num i64) (Add Expr Expr) (Sub Expr Expr)"
            " (Mul Expr Expr) (Xor Expr Expr) (And Expr Expr) (Or Expr Expr))",
            *rules,
            f"(let $out {egg_term(tree)})",
            f"(run {ITERATIONS})",
            "(extract $out)",
        ]
    )
    with tempfile.TemporaryDirectory(prefix="egglog-case-") as scratch:
        path = Path(scratch) / "case.egg"
        path.write_text(program + "\n")
        completed = subprocess.run(
            [str(egglog), str(path)], capture_output=True, text=True,
            timeout=timeout, check=False,
        )
    if completed.returncode != 0:
        raise RuntimeError(completed.stderr.strip()[:200])
    lines = [line for line in completed.stdout.splitlines() if line.startswith("(")]
    if not lines:
        raise RuntimeError("egglog printed no extracted term")
    return sexpr_tree(parse_sexpr(lines[-1]))


def replay(compiler_lab, case_value, work, timeout):
    bundle = work / "bundle"
    bundle.mkdir()
    (bundle / "config.json").write_text(json.dumps({
        "schema": 1, "lane": "clif", "daemons": [],
        "toolchain": "1.99.0", "timeout_ms": 120000,
    }, indent=2) + "\n")
    (bundle / "case.json").write_text(json.dumps(case_value, indent=2) + "\n")
    out = work / "out"
    completed = subprocess.run(
        [str(compiler_lab), "replay", str(bundle), "--out", str(out)],
        capture_output=True, text=True, timeout=timeout, check=False,
    )
    report_path = out / "report.json"
    report = json.loads(report_path.read_text()) if report_path.is_file() else {}
    return {
        "exit": completed.returncode,
        "expected": report.get("expected"),
        "observations": {
            item.get("backend"): {"outcome": item.get("outcome"),
                                  "values": item.get("values")}
            for item in report.get("observations", [])
        },
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--egglog", default=str(EGGLOG))
    parser.add_argument("--compiler-lab", default=str(COMPILER_LAB))
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--out", default=str(LANE / "receipt.json"))
    args = parser.parse_args()
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    out.parent.mkdir(parents=True, exist_ok=True)
    egglog = Path(args.egglog)
    if not egglog.is_absolute():
        egglog = ROOT / egglog
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    for label, path in [("egglog", egglog), ("compiler lab", compiler_lab)]:
        if not path.is_file():
            return unavailable(f"The {label} binary is absent at {path}", out)
    version = subprocess.run(
        [str(egglog), "--version"], capture_output=True, text=True, check=False
    ).stdout.strip()
    if PIN not in version:
        return unavailable(f"The egglog build changed: {version}", out)

    original_steps = [mixed_step(), mixed_step()]
    original_case = case(original_steps)
    tree = term_for(original_steps)
    extracted = run_egglog(egglog, tree, RULES, args.timeout)
    rewritten_steps = linearize(extracted)
    rewritten_case = case(rewritten_steps)

    original_work = Path(tempfile.mkdtemp(prefix="egglog-case-original-"))
    rewritten_work = Path(tempfile.mkdtemp(prefix="egglog-case-rewritten-"))
    original = replay(compiler_lab, original_case, original_work, args.timeout)
    rewritten = replay(compiler_lab, rewritten_case, rewritten_work, args.timeout)

    identity = run_egglog(egglog, tree, [], args.timeout)
    identity_steps = linearize(identity)
    identity_work = Path(tempfile.mkdtemp(prefix="egglog-case-identity-"))
    identity_replay = replay(compiler_lab, case(identity_steps), identity_work, args.timeout)

    wrong = run_egglog(egglog, tree, WRONG_RULES, args.timeout)
    wrong_steps = linearize(wrong)
    wrong_work = Path(tempfile.mkdtemp(prefix="egglog-case-wrong-"))
    wrong_replay = replay(compiler_lab, case(wrong_steps), wrong_work, args.timeout)

    single_tree = term_for([mixed_step()])
    single = run_egglog(egglog, single_tree, RULES, args.timeout)
    single_steps = linearize(single)
    single_work = Path(tempfile.mkdtemp(prefix="egglog-case-single-"))
    single_replay = replay(compiler_lab, case(single_steps), single_work, args.timeout)

    expected_matches = original["expected"] == rewritten["expected"]
    observed_matches = original["observations"] == rewritten["observations"]
    controls = {
        "identity": {
            "steps": identity_steps,
            "expected_matches": identity_replay["expected"] == original["expected"],
            "observations_match": identity_replay["observations"] == original["observations"],
        },
        "wrong-rule": {
            "steps": wrong_steps,
            "expected_matches": wrong_replay["expected"] == original["expected"],
        },
        "single-step": {
            "steps": single_steps,
            "expected_matches": single_replay["expected"]
            == replay(compiler_lab, case([mixed_step()]),
                      Path(tempfile.mkdtemp(prefix="egglog-case-single-base-")),
                      args.timeout)["expected"],
            "removed": 1 - len(single_steps),
        },
    }
    receipt = {
        "schema": 1,
        "egglog": {"path": str(egglog), "version": version, "sha256": digest(egglog)},
        "case": {
            "schema": 1,
            "steps": len(original_steps),
            "extracted": render_term(extracted),
            "rewritten_steps": rewritten_steps,
            "removed_steps": len(original_steps) - len(rewritten_steps),
        },
        "replay": {
            "original": original,
            "rewritten": rewritten,
            "expected_matches": expected_matches,
            "observations_match": observed_matches,
        },
        "controls": controls,
        "limits": [
            "The bridge accepts schema-1 mixed scalar steps only.",
            "The final observation is the only supported observation.",
            "The clif lane checks the replay, and the model computes the expected words.",
            "The cancellation rules cover xor, add, and sub pairs only.",
        ],
    }
    receipt["outcome"] = (
        "pass"
        if expected_matches
        and observed_matches
        and controls["identity"]["expected_matches"]
        and controls["identity"]["observations_match"]
        and not controls["wrong-rule"]["expected_matches"]
        and controls["single-step"]["expected_matches"]
        and controls["single-step"]["removed"] == 0
        else "failed"
    )
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({
        "outcome": receipt["outcome"],
        "removed_steps": receipt["case"]["removed_steps"],
        "expected_matches": expected_matches,
        "observations_match": observed_matches,
        "wrong_rule_differs": not controls["wrong-rule"]["expected_matches"],
    }))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

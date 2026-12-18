#!/usr/bin/env python3
"""Run the pinned egglog pilot over a small wrapping-u64 expression corpus.

The lane is opt-in. It reports unavailable when the pinned tool is absent.
"""

import argparse
import hashlib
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
TRIPLE = "arm64-apple-macosx14.0.0"
DATA_LAYOUT = "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32"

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


def unavailable(reason, out):
    receipt = {"outcome": "unavailable", "detail": reason}
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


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


def parse_term(term):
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
        if tokens[position] == ")":
            position += 1
        return (head, left, right)

    return parse()


def evaluate_ast(node, a, b):
    head = node[0]
    if head == "num":
        return node[1]
    if head == "var":
        return a if node[1] == "a" else b
    left = evaluate_ast(node[1], a, b)
    right = evaluate_ast(node[2], a, b)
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


def evaluate(term, a, b):
    return evaluate_ast(parse_term(term), a, b)


def render_term(node):
    head = node[0]
    if head == "num":
        value = node[1] - (1 << 64) if node[1] > (1 << 63) - 1 else node[1]
        return f"(Num {value})"
    if head == "var":
        return f'(Var "{node[1]}")'
    return f"({head} {render_term(node[1])} {render_term(node[2])})"


def node_count(node):
    if node[0] in ("num", "var"):
        return 1
    return 1 + node_count(node[1]) + node_count(node[2])


def is_num(node, value):
    return node[0] == "num" and node[1] == value


def greedy(node):
    if node[0] in ("num", "var"):
        return node
    left = greedy(node[1])
    right = greedy(node[2])
    head = node[0]
    if head == "Add" and is_num(right, 0):
        return left
    if head == "Sub" and is_num(right, 0):
        return left
    if head == "Mul" and is_num(right, 1):
        return left
    if head == "Xor":
        if is_num(right, 0) or is_num(left, 0):
            return left if is_num(right, 0) else right
        if left == right:
            return ("num", 0)
    if head == "And" and is_num(right, MASK):
        return left
    if head == "Or" and is_num(right, 0):
        return left
    if head == "Shl" and is_num(right, 0):
        return left
    if head == "Shr" and is_num(right, 0):
        return left
    if head == "Sub" and left == right:
        return ("num", 0)
    return (head, left, right)


LLI = Path("/nix/store/3kng3lq3x887gb3f3ml6c95yqndp1igh-llvm-21.1.8/bin/lli")


def emit_module(name, node, inputs):
    lines = ['@fmt = private constant [6 x i8] c"%llu\\0A\\00"',
             "declare i32 @printf(ptr, ...)"]
    body = []
    counter = 0

    def fresh(prefix):
        nonlocal counter
        counter += 1
        return f"%{prefix}{counter}"

    def render(node):
        head = node[0]
        if head == "num":
            return str(node[1])
        if head == "var":
            return f"%arg_{node[1]}"
        left = render(node[1])
        right = render(node[2])
        target = fresh("t")
        if head == "Shl":
            body.append(f"  %cmp{counter} = icmp ult i64 {right}, 64")
            body.append(f"  {target} = shl i64 {left}, {right}")
            body.append(f"  %sel{counter} = select i1 %cmp{counter}, i64 {target}, i64 0")
            return f"%sel{counter}"
        if head == "Shr":
            body.append(f"  %cmp{counter} = icmp ult i64 {right}, 64")
            body.append(f"  {target} = lshr i64 {left}, {right}")
            body.append(f"  %sel{counter} = select i1 %cmp{counter}, i64 {target}, i64 0")
            return f"%sel{counter}"
        instruction = {"Add": "add", "Sub": "sub", "Mul": "mul",
                       "Xor": "xor", "And": "and", "Or": "or"}[head]
        body.append(f"  {target} = {instruction} i64 {left}, {right}")
        return target

    result = render(node)
    lines.append(f"define i64 @{name}(i64 %arg_a, i64 %arg_b) {{")
    lines.append("entry:")
    lines.extend(body)
    lines.append(f"  ret i64 {result}")
    lines.append("}")
    lines.append("define i32 @main() {")
    lines.append("entry:")
    for a, b in inputs:
        call = fresh("call")
        lines.append(f"  {call} = call i64 @{name}(i64 {a}, i64 {b})")
        lines.append(f"  %p{call[2:]} = call i32 (ptr, ...) @printf(ptr @fmt, i64 {call})")
    lines.append("  ret i32 0")
    lines.append("}")
    return "\n".join(lines) + "\n"


def emit_pair_module(node):
    """Emit the two-i64-to-i64 probe without a harness."""
    lines = [
        f'target datalayout = "{DATA_LAYOUT}"',
        f'target triple = "{TRIPLE}"',
        "",
        "define i64 @probe(i64 %a, i64 %b) {",
    ]
    body = []
    counter = 0

    def fresh(prefix):
        nonlocal counter
        counter += 1
        return f"%{prefix}{counter}"

    def render(node):
        head = node[0]
        if head == "num":
            return str(node[1])
        if head == "var":
            return "%a" if node[1] == "a" else "%b"
        left = render(node[1])
        right = render(node[2])
        target = fresh("t")
        if head == "Shl":
            body.append(f"  %cmp{counter} = icmp ult i64 {right}, 64")
            body.append(f"  {target} = shl i64 {left}, {right}")
            body.append(f"  %sel{counter} = select i1 %cmp{counter}, i64 {target}, i64 0")
            return f"%sel{counter}"
        if head == "Shr":
            body.append(f"  %cmp{counter} = icmp ult i64 {right}, 64")
            body.append(f"  {target} = lshr i64 {left}, {right}")
            body.append(f"  %sel{counter} = select i1 %cmp{counter}, i64 {target}, i64 0")
            return f"%sel{counter}"
        instruction = {"Add": "add", "Sub": "sub", "Mul": "mul",
                       "Xor": "xor", "And": "and", "Or": "or"}[head]
        body.append(f"  {target} = {instruction} i64 {left}, {right}")
        return target

    result = render(node)
    lines.extend(body)
    lines.append(f"  ret i64 {result}")
    lines.append("}")
    return "\n".join(lines) + "\n"


def run_egglog(egglog, text):
    with tempfile.TemporaryDirectory(prefix="egglog-") as scratch:
        path = Path(scratch) / "pilot.egg"
        path.write_text(text)
        run = subprocess.run(
            [str(egglog), str(path)], capture_output=True, text=True, timeout=600
        )
    terms = [line for line in run.stdout.splitlines() if line.startswith("(")]
    return run.returncode, terms, run.stderr


def check_pair(compiler_lab, alive_tv, timeout, source, target, work):
    """Check one extracted term against its source under all input pairs."""
    (work / "source").mkdir()
    (work / "target").mkdir()
    (work / "source/probe.ll").write_text(emit_pair_module(parse_term(source)))
    (work / "target/probe.ll").write_text(emit_pair_module(parse_term(target)))
    request = {
        "schema": 1,
        "kind": "compiler-lab-llvm-pair-request",
        "source_module": {"path": "source/probe.ll", "entry": "probe",
                          "triple": TRIPLE, "data_layout": DATA_LAYOUT},
        "target_module": {"path": "target/probe.ll", "entry": "probe",
                          "triple": TRIPLE, "data_layout": DATA_LAYOUT},
        "relation": "equivalence",
        "direction": "both",
        "triples": {"source": TRIPLE, "target": TRIPLE},
        "data_layouts": {"source": DATA_LAYOUT, "target": DATA_LAYOUT},
        "arguments": ["i64", "i64"],
        "result": "i64",
        "calling_convention": "ccc",
        "attributes": [],
        "input_domain": "all-u64-pairs",
        "poison_policy": "exclude",
        "permitted_externals": [],
    }
    request_path = work / "request.json"
    request_path.write_text(json.dumps(request, indent=2) + "\n")
    checked = subprocess.run(
        [
            str(compiler_lab),
            "validate",
            "llvm-pair",
            "--request",
            str(request_path),
            "--alive-tv",
            str(alive_tv),
            "--timeout-ms",
            "900000",
            "--max-storage-mib",
            "4096",
            "--out",
            str(work / "pair-out"),
        ],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    report_path = work / "pair-out/report.json"
    report = json.loads(report_path.read_text()) if report_path.is_file() else {}
    return {
        "exit": checked.returncode,
        "outcome": report.get("outcome"),
        "detail": report.get("detail"),
        "work": str(work),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--egglog", default=str(EGGLOG))
    parser.add_argument(
        "--alive-tv", default=str(ROOT / ".tools/llvm-translation/bin/alive-tv")
    )
    parser.add_argument("--compiler-lab", default="target/debug/compiler-lab")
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
    alive_tv = Path(args.alive_tv)
    if not alive_tv.is_absolute():
        alive_tv = ROOT / alive_tv
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    if not egglog.is_file():
        return unavailable("The pinned egglog binary is absent", out)
    if not alive_tv.is_file():
        return unavailable(f"The pinned Alive2 checker is absent at {alive_tv}", out)
    if not compiler_lab.is_file():
        return unavailable(f"The compiler lab binary is absent at {compiler_lab}", out)
    version = subprocess.run(
        [str(egglog), "--version"], capture_output=True, text=True, check=False
    ).stdout.strip()
    if PIN not in version:
        return unavailable(f"The egglog build changed: {version}", out)
    cases = dict(CASES)
    cases.update({MUTANT_CASE[0]: MUTANT_CASE[1]})
    code, terms, stderr = run_egglog(egglog, program(RULES, cases, 5))
    if code != 0 or len(terms) != len(cases):
        return unavailable(f"The egglog run failed: {stderr.strip()[:200]}", out)
    extracted = dict(zip(cases, terms))
    mutant_code, mutant_terms, mutant_stderr = run_egglog(
        egglog, program(RULES + [MUTANT_RULE], cases, 5)
    )
    if mutant_code != 0 or len(mutant_terms) != len(cases):
        return unavailable(f"The mutant run failed: {mutant_stderr.strip()[:200]}", out)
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
    modules = {}
    module_runs = {}
    if LLI.is_file():
        for name in cases:
            term = extracted[name]
            text = emit_module(name, parse_term(term), inputs)
            with tempfile.TemporaryDirectory(prefix="egglog-llvm-") as scratch:
                path = Path(scratch) / f"{name}.ll"
                path.write_text(text)
                run = subprocess.run(
                    [str(LLI), str(path)], capture_output=True, text=True, timeout=600
                )
            observed = [int(line) for line in run.stdout.split() if line.isdigit()]
            modules[name] = text
            expected = [evaluate(cases[name], a, b) for a, b in inputs]
            module_runs[name] = {
                "exit_code": run.returncode,
                "observed_matches": sum(1 for o, e in zip(observed, expected) if o == e),
                "total": len(inputs),
            }
    module_ok = all(entry["observed_matches"] == entry["total"]
                    and entry["exit_code"] == 0 for entry in module_runs.values())
    baselines = {"identity": {}, "greedy": {}}
    for name in CASES:
        original = parse_term(CASES[name])
        rewritten = greedy(original)
        for label, tree in (("identity", original), ("greedy", rewritten)):
            term_text = render_term(tree)
            matches = sum(
                1 for a, b in inputs if evaluate_ast(tree, a, b) == evaluate_ast(original, a, b)
            )
            baselines[label][name] = {
                "term": term_text,
                "nodes": node_count(rewritten if label == "greedy" else original),
                "matches": matches,
                "total": len(inputs),
            }
    baseline_ok = all(
        entry["matches"] == entry["total"]
        for group in baselines.values() for entry in group.values()
    )
    pairs = {}
    pair_ok = True
    for name in CASES:
        work = Path(tempfile.mkdtemp(prefix=f"egglog-pair-{name}-"))
        pairs[name] = check_pair(
            compiler_lab, alive_tv, args.timeout, CASES[name], extracted[name], work
        )
        pair_ok = pair_ok and pairs[name]["outcome"] == "pass"
    mutant_work = Path(tempfile.mkdtemp(prefix="egglog-pair-mutant-"))
    mutant_pair = check_pair(
        compiler_lab,
        alive_tv,
        args.timeout,
        MUTANT_CASE[1],
        mutant_extracted[MUTANT_CASE[0]],
        mutant_work,
    )
    mutant_pair_rejected = mutant_pair["outcome"] != "pass"
    receipt = {
        "outcome": "pass" if (accepted and mutant_rejected and baseline_ok
                              and pair_ok and mutant_pair_rejected
                              and (not module_runs or module_ok)) else "failed",
        "pin": {"binary": str(egglog), "version": version},
        "checker": {"path": str(alive_tv), "sha256": sha256(alive_tv)},
        "rules": RULES,
        "iterations": 5,
        "cases": cases,
        "extracted": extracted,
        "inputs": len(inputs),
        "comparisons": comparisons,
        "baselines": baselines,
        "modules": modules,
        "module_runs": module_runs,
        "pairs": pairs,
        "mutant": {
            "rule": MUTANT_RULE,
            "case": MUTANT_CASE[0],
            "extracted": mutant_extracted[MUTANT_CASE[0]],
            "rejected": mutant_rejected,
            "matches": mutant_matches,
            "total": len(inputs),
        },
        "mutant_pair": {**mutant_pair, "rejected": mutant_pair_rejected},
        "limit": "The pilot covers loop-free wrapping-u64 expressions. Alive2 checks every extracted term against its source on all input pairs. The expression-to-LLVM emission is trusted.",
    }
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"],
                      "mutant_rejected": mutant_rejected,
                      "pairs": pair_ok,
                      "mutant_pair_rejected": mutant_pair_rejected}))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())

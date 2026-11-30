#!/usr/bin/env python3
"""Fold the retained Noble graph with egglog and check the result.

The source and certified graphs come from the optimization-pilot fixture.
The frozen rule folds constant additions. The extracted graph must match
the producer's certified graph, and Alive2 must prove the LLVM pair.
"""

import argparse
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
FIXTURE = ROOT / "tests/fixtures/optimization-pilot/noble/artifacts"
SOURCE = FIXTURE / "foldable.graph"
CERTIFIED = FIXTURE / "foldable-rewritten.graph"
EGGLOG = ROOT / ".tools/egglog/bin/egglog"
ALIVE_TV = ROOT / ".tools/llvm-translation/bin/alive-tv"
COMPILER_LAB = ROOT / "target/debug/compiler-lab"
PIN = "d89bc58a"
TRIPLE = "x86_64-unknown-linux-gnu"
DATA_LAYOUT = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
RULES = [
    "(rewrite (Add (Num a) (Num b)) (Num (+ a b)))",
    "(rewrite (Sub (Num a) (Num b)) (Num (- a b)))",
    "(rewrite (Mul (Num a) (Num b)) (Num (* a b)))",
]
WRONG_RULES = [
    "(rewrite (Add (Num a) (Num b)) (Num (- a b)))",
]
ITERATIONS = 5


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def unavailable(reason, out):
    receipt = {"outcome": "unavailable", "detail": reason}
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def parse_graph(text):
    """Parse one ngraph-i64 text into a (operator, left, right) tree."""
    nodes = {}
    root = None
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("ngraph-") or line.startswith("subject ") or line.startswith("slot "):
            continue
        if line.startswith("out "):
            root = line.split()[1]
            continue
        name, expression = line.split(" = ", 1)
        parts = expression.split()
        if parts[0] == "input":
            nodes[name] = ("input", int(parts[1]))
        elif parts[0] == "const":
            nodes[name] = ("num", int(parts[2]))
        elif parts[0] in ("i64.add", "i64.sub", "i64.mul"):
            operator = {"i64.add": "add", "i64.sub": "sub", "i64.mul": "mul"}[parts[0]]
            nodes[name] = (operator, nodes[parts[1]], nodes[parts[2]])
        else:
            raise ValueError(f"unsupported graph node {parts[0]}")
    if root is None or root not in nodes:
        raise ValueError("the graph has no output node")
    return nodes[root]


def egg_term(tree):
    head = tree[0]
    if head == "input":
        return f"(Input {tree[1]})"
    if head == "num":
        return f"(Num {tree[1]})"
    return f"({head.capitalize()} {egg_term(tree[1])} {egg_term(tree[2])})"


def render_term(tree):
    head = tree[0]
    if head == "input":
        return f"input{tree[1]}"
    if head == "num":
        return str(tree[1])
    return f"({head} {render_term(tree[1])} {render_term(tree[2])})"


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
    if not isinstance(node, list):
        raise ValueError(f"unexpected atom {node}")
    head = node[0]
    if head == "Input":
        return ("input", int(node[1]))
    if head == "Num":
        return ("num", int(node[1]))
    operator = {"Add": "add", "Sub": "sub", "Mul": "mul"}[head]
    return (operator, sexpr_tree(node[1]), sexpr_tree(node[2]))


def render_graph(tree, subject):
    lines = [
        "ngraph-ir/0 ngraph-i64/0",
        f"subject authored {subject} closure -",
        "slot input i64",
        "slot input i64",
    ]
    names = {}
    counter = 0

    def emit(node):
        nonlocal counter
        if node in names:
            return names[node]
        name = f"%{counter}"
        counter += 1
        names[node] = name
        if node[0] == "input":
            lines.append(f"{name} = input {node[1]}")
        elif node[0] == "num":
            lines.append(f"{name} = const i64 {node[1]}")
        else:
            operator = {"add": "i64.add", "sub": "i64.sub", "mul": "i64.mul"}[node[0]]
            left = emit(node[1])
            right = emit(node[2])
            lines.append(f"{name} = {operator} {left} {right}")
        return name

    output = emit(tree)
    lines.append(f"out {output}")
    return "\n".join(lines) + "\n"


def emit_llvm(tree):
    lines = [
        f'target datalayout = "{DATA_LAYOUT}"',
        f'target triple = "{TRIPLE}"',
        "",
        "define i64 @noble_i64(i64 %a0, i64 %a1) {",
        "entry:",
    ]
    names = {}
    counter = 0

    def emit(node):
        nonlocal counter
        if node in names:
            return names[node]
        if node[0] == "input":
            return f"%a{node[1]}"
        name = f"%v{counter}"
        counter += 1
        names[node] = name
        if node[0] == "num":
            lines.append(f"  {name} = add i64 {node[1]}, 0")
        else:
            operator = {"add": "add", "sub": "sub", "mul": "mul"}[node[0]]
            left = emit(node[1])
            right = emit(node[2])
            lines.append(f"  {name} = {operator} i64 {left}, {right}")
        return name

    result = emit(tree)
    lines.append(f"  ret i64 {result}")
    lines.append("}")
    return "\n".join(lines) + "\n"


def run_egglog(egglog, tree, rules, timeout):
    program = "\n".join(
        [
            "(datatype Expr (Input i64) (Num i64) (Add Expr Expr) (Sub Expr Expr) (Mul Expr Expr))",
            *rules,
            f"(let $out {egg_term(tree)})",
            f"(run {ITERATIONS})",
            "(extract $out)",
        ]
    )
    with tempfile.TemporaryDirectory(prefix="egglog-noble-") as scratch:
        path = Path(scratch) / "noble.egg"
        path.write_text(program + "\n")
        completed = subprocess.run(
            [str(egglog), str(path)],
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    if completed.returncode != 0:
        raise RuntimeError(completed.stderr.strip()[:200])
    lines = [line for line in completed.stdout.splitlines() if line.startswith("(")]
    if not lines:
        raise RuntimeError("egglog printed no extracted term")
    return sexpr_tree(parse_sexpr(lines[-1]))


def no_verdict(status, detail):
    return {"status": status, "outcome": None, "checker_outcome": None, "detail": detail}


def read_pair_report(path):
    try:
        report = json.loads(path.read_bytes())
    except FileNotFoundError:
        return no_verdict("missing_report", f"The pair report is absent at {path}.")
    except OSError as error:
        return no_verdict("unreadable_report", str(error))
    except ValueError as error:
        return no_verdict("invalid_report", str(error))
    if not isinstance(report, dict) or not isinstance(report.get("outcome"), str):
        return no_verdict("invalid_report", "The pair report needs an outcome string.")
    verdict = None
    if "checker" in report:
        checker = report["checker"]
        if not isinstance(checker, dict) or not isinstance(checker.get("outcome"), str):
            return no_verdict("invalid_report", "The checker result needs an outcome string.")
        verdict = checker["outcome"]
    return {"status": "reported", "outcome": report["outcome"], "checker_outcome": verdict,
            "detail": report.get("detail")}


# r[impl validation.noble_refutation]
def checker_refuted(pair):
    return (pair["exit"], pair["outcome"], pair["checker_outcome"]) == (1, "fail", "refuted")


def check_pair(compiler_lab, alive_tv, timeout, source, target, work):
    (work / "source").mkdir()
    (work / "target").mkdir()
    (work / "source/probe.ll").write_text(emit_llvm(source))
    (work / "target/probe.ll").write_text(emit_llvm(target))
    request = {
        "schema": 1,
        "kind": "compiler-lab-llvm-pair-request",
        "source_module": {"path": "source/probe.ll", "entry": "noble_i64",
                          "triple": TRIPLE, "data_layout": DATA_LAYOUT},
        "target_module": {"path": "target/probe.ll", "entry": "noble_i64",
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
    command = [
        str(compiler_lab), "validate", "llvm-pair", "--request", str(request_path),
        "--alive-tv", str(alive_tv), "--timeout-ms", "900000", "--max-storage-mib", "4096",
        "--out", str(work / "pair-out"),
    ]
    try:
        completed = subprocess.run(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   timeout=timeout, check=False)
    except subprocess.TimeoutExpired as error:
        code, stderr = None, error.stderr
        result = no_verdict("timeout", f"The pair command exceeded {timeout:g} seconds.")
    except OSError as error:
        code, stderr = None, None
        result = no_verdict("unavailable", str(error))
    else:
        code, stderr = completed.returncode, completed.stderr
        result = read_pair_report(work / "pair-out/report.json")
    result.update(exit=code, work=str(work))
    if stderr:
        result["stderr"] = stderr[-2000:].decode(errors="replace").strip()
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--egglog", default=str(EGGLOG))
    parser.add_argument("--alive-tv", default=str(ALIVE_TV))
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
    alive_tv = Path(args.alive_tv)
    if not alive_tv.is_absolute():
        alive_tv = ROOT / alive_tv
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    for label, path in [("egglog", egglog), ("Alive2", alive_tv), ("compiler lab", compiler_lab)]:
        if not path.is_file():
            return unavailable(f"The {label} binary is absent at {path}", out)
    version = subprocess.run(
        [str(egglog), "--version"], capture_output=True, text=True, check=False
    ).stdout.strip()
    if PIN not in version:
        return unavailable(f"The egglog build changed: {version}", out)
    source_text = SOURCE.read_text()
    certified_text = CERTIFIED.read_text()
    source = parse_graph(source_text)
    certified = parse_graph(certified_text)
    extracted = run_egglog(egglog, source, RULES, args.timeout)
    identity = run_egglog(egglog, source, [], args.timeout)
    wrong = run_egglog(egglog, source, WRONG_RULES, args.timeout)
    pair_work = Path(tempfile.mkdtemp(prefix="egglog-noble-pair-"))
    pair = check_pair(compiler_lab, alive_tv, args.timeout, source, extracted, pair_work)
    wrong_work = Path(tempfile.mkdtemp(prefix="egglog-noble-wrong-"))
    wrong_pair = check_pair(compiler_lab, alive_tv, args.timeout, source, wrong, wrong_work)
    stale = parse_graph(source_text.replace("const i64 3", "const i64 4", 1))
    controls = {
        "identity": {"changed": identity != source, "matches": identity == source},
        "wrong-fold": {"extracted": render_term(wrong), "pair": wrong_pair,
                       "refuted": checker_refuted(wrong_pair)},
        "stale-source": {"matches": extracted == stale},
    }
    graphs = {
        "foldable": {
            "path": str(SOURCE.relative_to(ROOT)),
            "sha256": digest(SOURCE),
            "graph": source_text,
            "changed": extracted != source,
            "extracted": render_term(extracted),
            "certified": {"path": str(CERTIFIED.relative_to(ROOT)),
                          "sha256": digest(CERTIFIED), "graph": certified_text},
            "certified_matches": extracted == certified,
            "pair": pair,
        }
    }
    for name in ["subtractive", "wrapping"]:
        path = SOURCE.parent / f"{name}.graph"
        text = path.read_text()
        tree = parse_graph(text)
        rewritten = run_egglog(egglog, tree, RULES, args.timeout)
        work = Path(tempfile.mkdtemp(prefix=f"egglog-noble-{name}-"))
        checked = check_pair(compiler_lab, alive_tv, args.timeout, tree, rewritten, work)
        graphs[name] = {
            "path": str(path.relative_to(ROOT)),
            "sha256": digest(path),
            "graph": text,
            "changed": rewritten != tree,
            "extracted": render_term(rewritten),
            "certified": None,
            "certified_matches": None,
            "pair": checked,
        }
    receipt = {
        "schema": 1,
        "egglog": {"path": str(egglog), "version": version, "sha256": digest(egglog)},
        "checker": {"path": str(alive_tv), "sha256": digest(alive_tv)},
        "source": {"path": str(SOURCE.relative_to(ROOT)), "sha256": digest(SOURCE),
                   "graph": source_text},
        "certified": {"path": str(CERTIFIED.relative_to(ROOT)),
                      "sha256": digest(CERTIFIED), "graph": certified_text},
        "rules": RULES,
        "iterations": ITERATIONS,
        "extracted": render_term(extracted),
        "extracted_graph": render_graph(
            extracted, hashlib.sha256(render_graph(extracted, "").encode()).hexdigest()
        ),
        "certified_matches": extracted == certified,
        "pair": pair,
        "graphs": graphs,
        "controls": controls,
        "limits": [
            "The rule folds non-overflowing i64 constants in the foldable graph.",
            "The subtractive and wrapping graphs stay unchanged.",
            "The producer's graph-to-LLVM lowering stays trusted.",
            "The pair check covers the emitted two-i64-to-i64 modules only.",
        ],
    }
    receipt["outcome"] = (
        "pass"
        if receipt["certified_matches"]
        and all(entry["pair"]["outcome"] == "pass" for entry in graphs.values())
        and controls["identity"]["matches"]
        and not controls["stale-source"]["matches"]
        and controls["wrong-fold"]["refuted"]
        else "failed"
    )
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({
        "outcome": receipt["outcome"],
        "certified_matches": receipt["certified_matches"],
        "pairs": {name: entry["pair"]["outcome"] for name, entry in graphs.items()},
        "wrong_pair": wrong_pair["outcome"],
        "wrong_checker": wrong_pair["checker_outcome"],
        "wrong_fold_refuted": controls["wrong-fold"]["refuted"],
    }))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

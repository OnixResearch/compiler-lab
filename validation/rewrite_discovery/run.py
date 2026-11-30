#!/usr/bin/env python3
"""Evaluate a frozen scalar experiment and retain exact LLVM pair evidence."""

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OPS = {"add": "Add", "mul": "Mul", "xor": "Xor"}
ATOMS = {"a": "A", "b": "B", 0: "Zero", 1: "One"}
MASK = (1 << 64) - 1


class Refused(ValueError):
    def __init__(self, reason, **identity):
        super().__init__(reason)
        self.identity = {"reason": reason, **identity}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def encode(term):
    return json.dumps(term, separators=(",", ":"))


def cost(term):
    return 1 + sum(map(cost, term[1:])) if isinstance(term, list) else 1


def key(term):
    return cost(term), encode(term)


def validate(term):
    if isinstance(term, list) and len(term) == 3 and term[0] in OPS:
        validate(term[1])
        validate(term[2])
    elif not (type(term) in (str, int) and term in ATOMS):
        raise Refused("outside-grammar", term=term)


def family(term):
    """Ignore operand order, input names and literal values, but retain tree shape."""
    def shape(node, names):
        if isinstance(node, list):
            return (node[0], *sorted(shape(child, names) for child in node[1:]))
        return (names.get(node, "literal"),)

    return min(shape(term, names) for names in ({"a": "a", "b": "b"}, {"a": "b", "b": "a"}))


def load(path, lock_path):
    raw = path.read_bytes()
    lock = json.loads(lock_path.read_text())
    identities = {"manifest": sha(raw), "runner": sha(Path(__file__).read_bytes())}
    if identities != lock:
        raise Refused("freeze-drift", expected=lock, observed=identities)
    manifest = json.loads(raw)
    if manifest["schema"] != 1:
        raise Refused("unknown-manifest-schema", observed=manifest["schema"])
    train, holdout, regressions = (manifest[name] for name in ("training", "holdout", "regression_only"))
    for term in (*train.values(), *holdout.values(), *manifest["controls"].values()):
        validate(term)
    seen = {family(term) for term in (*train.values(), *regressions.values())}
    for case, term in holdout.items():
        if family(term) in seen:
            raise Refused("family-overlap", case=case, family=family(term))
    ruler_discovery(manifest, path.parent)
    return manifest, identities


def sexp(term):
    if isinstance(term, list):
        return "(" + " ".join(sexp(item) for item in term) + ")"
    return str(term)


def ruler_discovery(manifest, here=HERE):
    """Bind the frozen rule set to a pinned Ruler run on the training split."""
    pin = manifest["discovery"]["ruler"]
    raw = (here / pin["report"]).read_bytes()
    observed = sha(raw)
    if observed != pin["report_sha256"]:
        raise Refused("ruler-report-drift", expected=pin["report_sha256"], observed=observed)
    report = json.loads(raw)
    if report["engine"] != "ruler" or report["ruler_revision"] != pin["revision"]:
        raise Refused("ruler-identity-drift", expected=pin["revision"],
                      observed=report["ruler_revision"], engine=report["engine"])
    if report.get("training_only") is not True or report.get("holdout_used") is not False:
        raise Refused("ruler-split-violation", training_only=report.get("training_only"),
                      holdout_used=report.get("holdout_used"))
    expected = sorted(sexp(term) for term in manifest["training"].values())
    if sorted(report["workload"]["terms"]) != expected:
        raise Refused("ruler-workload-drift", expected=expected, observed=report["workload"]["terms"])
    observed_rules = [[rule["lhs"], rule["rhs"]] for rule in report["rules"]]
    if observed_rules != manifest["inferred_rules"]:
        raise Refused("ruler-rule-drift", expected=manifest["inferred_rules"], observed=observed_rules)
    if any(rule["z3"] != "valid" for rule in report["rules"]):
        raise Refused("ruler-rule-unvalidated", rules=report["rules"])
    return {"engine": "ruler", "revision": pin["revision"], "report_sha256": observed,
            "adapter_source_sha256": pin["adapter"]["source_sha256"],
            "adapter_binary_sha256": pin["adapter"]["binary_sha256"],
            "z3": pin["z3"], "workload": report["workload"], "rules": report["rules"],
            "cost": [[rule["lhs_cost"], rule["rhs_cost"]] for rule in report["rules"]],
            "seconds": report["seconds"]}


def subterms(term):
    yield term
    if isinstance(term, list):
        for child in term[1:]:
            yield from subterms(child)


def value(term, a, b):
    if isinstance(term, list):
        op, l, r = term
        x, y = value(l, a, b), value(r, a, b)
        if op == "add":
            return (x + y) & MASK
        if op == "mul":
            return (x * y) & MASK
        return x ^ y
    return {"a": a, "b": b}.get(term, term)


def pattern(term):
    if isinstance(term, list):
        return [term[0], *map(pattern, term[1:])]
    return "?" + term if term in ("a", "b") else term


def discover(training, settings):
    """Compare observed training subterms only. Sample agreement is not proof."""
    start = time.monotonic()
    terms = {encode(t): t for term in training.values() for t in subterms(term)}
    ordered = sorted(terms.values(), key=key)
    buckets, learned = {}, []
    comparisons = 0
    for term in ordered:
        signature = tuple(value(term, a, b) for a, b in settings["samples"])
        bucket = buckets.setdefault(signature, [])
        for smaller in bucket:
            comparisons += 1
            if comparisons > settings["pairs"]:
                return {"status": "bounded", "comparisons": comparisons - 1,
                        "seconds": time.monotonic() - start, "rules": []}
            available = set(t for t in subterms(term) if type(t) is str)
            used = set(t for t in subterms(smaller) if type(t) is str)
            if cost(smaller) < cost(term) and used <= available:
                learned.append([pattern(term), pattern(smaller)])
                break
        bucket.append(term)
    return {"status": "ok", "comparisons": comparisons, "terms": len(ordered),
            "seconds": time.monotonic() - start, "rules": learned}


def match(pattern_term, term, env):
    if isinstance(pattern_term, str) and pattern_term.startswith("?"):
        return env.setdefault(pattern_term, term) == term
    if isinstance(pattern_term, list):
        return (isinstance(term, list) and pattern_term[0] == term[0]
                and all(match(p, t, env) for p, t in zip(pattern_term[1:], term[1:])))
    return pattern_term == term


def substitute(term, env):
    if isinstance(term, list):
        return [term[0], *(substitute(t, env) for t in term[1:])]
    return env.get(term, term)


def steps(term, rules):
    for lhs, rhs in rules:
        env = {}
        if match(lhs, term, env):
            yield substitute(rhs, env)
    if isinstance(term, list):
        op, l, r = term
        yield from ([op, new, r] for new in steps(l, rules))
        yield from ([op, l, new] for new in steps(r, rules))


def greedy(term, rules, rounds):
    for _ in range(rounds):
        candidate = min(steps(term, rules), key=key, default=term)
        if cost(candidate) >= cost(term):
            return "ok", term
        term = candidate
    return ("bounded" if any(cost(t) < cost(term) for t in steps(term, rules)) else "ok"), term


def egg(term):
    if isinstance(term, list):
        return f"({OPS[term[0]]} {egg(term[1])} {egg(term[2])})"
    return f"({ATOMS[term]})" if term in ATOMS else "v" + term[1:]


def extracted(text):
    nodes = re.findall(r"\(|\)|[^\s()]+", text)
    stack = [[]]
    for token in nodes:
        if token == "(":
            stack.append([])
        elif token == ")" and len(stack) > 1:
            tree = stack.pop()
            stack[-1].append(tree)
        elif token != ")":
            stack[-1].append(token)
        else:
            raise ValueError("unbalanced extraction")
    if len(stack) != 1 or len(stack[0]) != 1 or not isinstance(stack[0][0], list):
        raise ValueError("expected one variant list")

    def decode(node):
        if isinstance(node, list) and len(node) == 1:
            for value, ctor in ATOMS.items():
                if node[0] == ctor:
                    return value
        if isinstance(node, list) and len(node) == 3:
            for op, ctor in OPS.items():
                if node[0] == ctor:
                    return [op, decode(node[1]), decode(node[2])]
        raise ValueError("outside extraction grammar")

    return [decode(node) for node in stack[0][0]]


def emit(term):
    lines = ["define i64 @probe(i64 %a, i64 %b) {"]

    def walk(node):
        if not isinstance(node, list):
            return str(node) if type(node) is int else "%" + node
        op, l, r = node
        left, right = walk(l), walk(r)
        reg = f"%t{len(lines)}"
        lines.append(f"  {reg} = {op} i64 {left}, {right}")
        return reg

    result = walk(term)
    return "\n".join([*lines, f"  ret i64 {result}", "}", ""])


def tool_identity(spec, path):
    p = Path(path).resolve()
    info = {**spec, "resolved": str(p), "observed_sha256": None, "status": "missing"}
    if p.is_file() and os.access(p, os.X_OK):
        info["observed_sha256"] = sha(p.read_bytes())
        info["status"] = "ok" if info["observed_sha256"] == spec["sha256"] else "pin-mismatch"
    return info


def execute(tool, args, cwd, budget):
    receipt = {"argv": args, "tool": tool["resolved"], "exit": None, "stdout": "", "stderr": ""}
    if tool["status"] != "ok":
        return {**receipt, "status": tool["status"]}
    start = time.monotonic()
    try:
        result = subprocess.run([tool["resolved"], *args], cwd=cwd, capture_output=True,
                                timeout=budget["seconds"], check=False)
        receipt.update(status="ok" if result.returncode == 0 else "tool-error", exit=result.returncode,
                       stdout=result.stdout.decode(errors="replace"), stderr=result.stderr.decode(errors="replace"))
    except subprocess.TimeoutExpired as error:
        receipt.update(status="bounded", stdout=(error.stdout or b"").decode(errors="replace"),
                       stderr=(error.stderr or b"").decode(errors="replace"))
    except OSError as error:
        receipt.update(status="tool-error", stderr=str(error))
    return {**receipt, "seconds": time.monotonic() - start}


def egglog(term, rules, tool, cwd, budget):
    constructors = [*(f"({ctor})" for ctor in ATOMS.values()),
                    *(f"({ctor} Term Term)" for ctor in OPS.values())]
    program = "\n".join([
        f"(datatype Term {' '.join(constructors)})",
        *(f"(rewrite {egg(lhs)} {egg(rhs)})" for lhs, rhs in rules),
        f"(let $input {egg(term)})", f"(run {budget['rounds']})",
        f"(extract $input {budget['variants']})", "",
    ])
    (cwd / "input.egg").write_text(program)
    receipt = {**execute(tool, ["input.egg"], cwd, budget), "program": program}
    if receipt["status"] != "ok":
        return receipt, None
    try:
        candidates = extracted(receipt["stdout"])
        candidate = min(candidates, key=key)
    except ValueError:
        return {**receipt, "status": "unverified", "reason": "invalid-variant-output"}, None
    if len(candidates) >= budget["variants"]:
        receipt.update(status="bounded", reason="variant-cap")
    return {**receipt, "variants": len(candidates)}, candidate


def checker_status(receipt):
    if receipt["status"] == "bounded":
        return "bounded"
    text = receipt["stdout"] + "\n" + receipt["stderr"]
    labels = ("correct transformations", "incorrect transformations", "failed-to-prove transformations", "Alive2 errors")
    counts = [re.findall(rf"^\s*(\d+) {label}\s*$", text, re.MULTILINE) for label in labels]
    if receipt["exit"] is not None and counts[1] == ["1"] and "Transformation doesn't verify!" in text:
        return "refuted"
    if re.search(r"\b(?:timeout|timed out|resource limit)\b", text, re.IGNORECASE):
        return "bounded"
    if receipt["status"] == "ok" and counts == [["1"], ["0"], ["0"], ["0"]]:
        return "verified"
    return "unverified"


def module(text):
    return {"llvm": text, "sha256": sha(text.encode())}


def check(source, candidate, tool, cwd, budget):
    for name, item in (("source.ll", source), ("candidate.ll", candidate)):
        (cwd / name).write_bytes(item["llvm"].encode())
    directions = {}
    for name, first, second in (("forward", "source.ll", "candidate.ll"),
                                ("reverse", "candidate.ll", "source.ll")):
        receipt = execute(tool, ["--disable-undef-input", "--disable-poison-input",
                                 f"--smt-to={budget['smt_ms']}", first, second], cwd, budget)
        directions[name] = {**receipt, "verdict": checker_status(receipt)}
    verdicts = {d["verdict"] for d in directions.values()}
    verdict = next(status for status in ("refuted", "bounded", "unverified", "verified") if status in verdicts)
    return {"verdict": verdict, "directions": directions}


def cell(term, strategy, rules, tools, cwd, budget):
    source = module(emit(term))
    if strategy == "identity":
        transform, candidate = {"status": "ok"}, term
    elif strategy == "greedy":
        status, candidate = greedy(term, rules, budget["rounds"])
        transform = {"status": status}
    else:
        transform, candidate = egglog(term, rules, tools["egglog"], cwd, budget)
    result = {"strategy": strategy, "rules": rules, "source": source, "source_cost": cost(term),
              "candidate": candidate, "candidate_cost": None, "candidate_module": None, "check": None,
              "unchanged": None, "transform": transform}
    if candidate is not None:
        target = module(emit(candidate))
        result.update(candidate_cost=cost(candidate), candidate_module=target, unchanged=candidate == term,
                      check=check(source, target, tools["alive-tv"], cwd, budget))
    return result


def outcome(row, baseline):
    verdict = row["check"]["verdict"] if row["check"] else "unverified"
    if verdict == "refuted":
        return "refuted"
    if "bounded" in (verdict, row["transform"]["status"]):
        return "bounded"
    if verdict != "verified" or row["transform"]["status"] != "ok":
        return "unverified"
    baseline_verdict = baseline["check"]["verdict"] if baseline["check"] else "unverified"
    if "bounded" in (baseline["transform"]["status"], baseline_verdict):
        return "baseline-bounded"
    if baseline_verdict != "verified" or baseline["transform"]["status"] != "ok":
        return "baseline-unverified"
    delta = row["candidate_cost"] - baseline["candidate_cost"]
    if delta < 0 and row["candidate_cost"] < row["source_cost"]:
        return "checked-win"
    if row["unchanged"]:
        return "unchanged"
    return "tie" if delta == 0 else "higher-cost"


def evaluate(manifest, identities, tools):
    ruler = ruler_discovery(manifest)
    discovery = discover(manifest["training"], manifest["discovery"])
    if discovery["status"] != "ok" or discovery["rules"] != manifest["inferred_rules"]:
        raise Refused("discovery-drift-or-bound", expected=manifest["inferred_rules"], observed=discovery)
    if ruler["rules"] and [[rule["lhs"], rule["rhs"]] for rule in ruler["rules"]] != discovery["rules"]:
        raise Refused("ruler-cross-check-drift", expected=discovery["rules"], observed=ruler["rules"])
    fixed = manifest["fixed_rules"]
    learned = fixed + discovery["rules"]
    strategies = dict(zip(manifest["strategies"], ([], fixed, fixed, learned)))
    cases, controls = {}, {}
    with tempfile.TemporaryDirectory(prefix="rewrite-discovery-") as tmp:
        cwd = Path(tmp)
        budget = manifest["budget"]
        for name, term in manifest["holdout"].items():
            rows = {strategy: cell(term, strategy, rules, tools, cwd, budget)
                    for strategy, rules in strategies.items()}
            for row in rows.values():
                row["outcome"] = outcome(row, rows["greedy"])
            cases[name] = {"term": term, "family": family(term), "rows": rows}
        for name, term in manifest["controls"].items():
            control_tools = tools
            rules = discovery["rules"]
            if name == "wrong-rule":
                rules = manifest["wrong_rules"]
            if name == "no-tool":
                control_tools = {**tools, "alive-tv": {**tools["alive-tv"], "status": "disabled-control"}}
            row = cell(term, "control-egglog", rules, control_tools, cwd, budget)
            expected = {"sound": "verified", "wrong-rule": "refuted", "no-tool": "unverified"}[name]
            controls[name] = {"term": term, "row": row, "expected_check": expected,
                              "matched": bool(row["check"] and row["check"]["verdict"] == expected
                                              and not row["unchanged"] and row["transform"]["status"] == "ok")}
    totals = {strategy: dict(Counter(case["rows"][strategy]["outcome"] for case in cases.values()))
              for strategy in strategies}
    family_totals = {}
    for case in cases.values():
        counts = family_totals.setdefault(encode(case["family"]), {s: Counter() for s in strategies})
        for strategy, row in case["rows"].items():
            counts[strategy][row["outcome"]] += 1
    return {"schema": 1, "status": "complete", "identities": identities, "manifest": manifest,
            "tools": tools, "ruler": ruler, "discovery": discovery, "cases": cases,
            "controls": controls,
            "denominator": {"cases": len(cases), "cells": len(cases) * len(strategies)},
            "totals": totals, "family_totals": family_totals}


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Use Python 3, the egglog build from nix/setup-egglog.py, and the repository "
               "LLVM translation tools' alive-tv. The manifest pins exact executable hashes. "
               "Use --egglog and --alive-tv for copies of those binaries. Other builds need "
               "a new freeze. The inferred rules come from the pinned Ruler training report, "
               "and the local miner is a cross-check.",
    )
    parser.add_argument("--manifest", type=Path, default=HERE / "experiment.json")
    parser.add_argument("--egglog", type=Path)
    parser.add_argument("--alive-tv", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        manifest, identities = load(args.manifest, HERE / "freeze.json")
        paths = {"egglog": args.egglog, "alive-tv": args.alive_tv}
        tools = {name: tool_identity(spec, paths[name] or ROOT / spec["path"])
                 for name, spec in manifest["tools"].items()}
        report = evaluate(manifest, identities, tools)
    except Refused as error:
        report = {"schema": 1, "status": "refused", **error.identity}
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    return 0 if report["status"] == "complete" else 1


if __name__ == "__main__":
    raise SystemExit(main())

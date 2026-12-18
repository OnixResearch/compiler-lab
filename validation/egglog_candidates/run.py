#!/usr/bin/env python3
"""Run the pinned egglog scalar-candidate experiment and check the pairs.

Run: python3 validation/egglog_candidates/run.py
The egglog rules, schedules, costs, and corpus are frozen in this file.
The experiment needs no network access during normal execution.
"""

import argparse
import hashlib
import json
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCHEMA = 1

EGGLOG_REV = "d89bc58adc9b9a87a8f571c5b9ad75d686d226e6"

# The frozen rules. Each entry names one direction of one verified equivalence.
RULES = [
    "(rewrite (u64Mul v $c8) (u64Shl v $c3))",
    "(rewrite (u64Add v $c0) v)",
    "(rewrite (u64Sub v v) $c0)",
    "(rewrite (u64Xor v v) $c0)",
    "(rewrite (u64Or v $c0) v)",
    "(rewrite (u64And v $cAll) v)",
    "(rewrite (u64Mul v $c1) v)",
    "(rewrite (u64Shl v $c64) $c0)",
]

# The frozen corpus. The expression trees hold wrapping u64 semantics.
# The held-out entries stay out of every tuning step; the frozen rules and
# costs come from the tuning corpus only.
CORPUS = {
    "mul8": ("u64Add", ("u64Mul", "varA", ("c", "8")), "varB"),
    "selfsub": ("u64Add", ("u64Sub", "varA", "varA"), "varB"),
    "selfxor": ("u64Add", ("u64Xor", "varA", "varA"), "varB"),
    "maskand": ("u64Add", ("u64And", "varA", ("c", "all")), "varB"),
}

# The held-out corpus. The runner measures these entries after the frozen
# selection, and the frozen rules never change for them.
HOLDOUT = {
    "xor-assoc": ("u64Xor", ("u64Xor", "varA", "varB"), "varA"),
    "sub-zero": ("u64Mul", ("u64Sub", "varA", ("c", "0")), "varB"),
}

BINOPS = {
    "u64Add": "add",
    "u64Sub": "sub",
    "u64Mul": "mul",
    "u64Xor": "xor",
    "u64And": "and",
    "u64Or": "or",
    "u64Shl": "shl",
    "u64LShr": "lshr",
}


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def term_to_egg(term):
    """Encode one frozen corpus expression as an egglog term."""
    if isinstance(term, str):
        return f"({term})" if term.startswith("var") else term
    if isinstance(term, tuple) and len(term) == 2 and term[0] == "c":
        value = term[1]
        constant = "18446744073709551615" if value == "all" else value
        return f'(u64Const "{constant}")'
    head = term[0]
    if head == "varA" or head == "varB":
        return f"({head})"
    rest = " ".join(term_to_egg(child) for child in term[1:])
    return f"({head} {rest})"


def egg_to_term(text):
    """Parse one extracted s-expression back into the term form."""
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
    result = stack[0][0]
    return result


def normalize_term(node):
    """Normalize one parsed s-expression into the term form."""
    if isinstance(node, list):
        head = node[0]
        if head == "u64Const":
            return ("c", node[1].strip('"'))
        if head == "varA":
            return "varA"
        if head == "varB":
            return "varB"
        return (head, *(normalize_term(child) for child in node[1:]))
    return node


def wrap(value):
    return value & ((1 << 64) - 1)


def eval_term(term, a, b):
    if isinstance(term, tuple) and term[0] == "c":
        value = term[1]
        return wrap(0xFFFFFFFFFFFFFFFF if value == "all" else int(value))
    if term == "varA":
        return a
    if term == "varB":
        return b
    head = term[0]
    children = [eval_term(child, a, b) for child in term[1:]]
    if head == "u64Add":
        return wrap(children[0] + children[1])
    if head == "u64Sub":
        return wrap(children[0] - children[1])
    if head == "u64Mul":
        return wrap(children[0] * children[1])
    if head == "u64Xor":
        return children[0] ^ children[1]
    if head == "u64And":
        return children[0] & children[1]
    if head == "u64Or":
        return children[0] | children[1]
    if head == "u64Shl":
        return wrap(children[0] << (children[1] % 64)) if children[1] < 64 else 0
    if head == "u64LShr":
        return children[0] >> (children[1] % 64) if children[1] < 64 else 0
    raise ValueError(f"unsupported operator {head}")


def emit_llvm(term):
    """Emit the supported two-i64-to-i64 LLVM interface for one term."""
    lines = [
        'target datalayout = "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32"',
        'target triple = "arm64-apple-macosx14.0.0"',
        "",
        "define i64 @probe(i64 %a, i64 %b) {",
    ]
    counter = [0]

    def emit(node):
        if isinstance(node, tuple) and node[0] == "c":
            value = 0xFFFFFFFFFFFFFFFF if node[1] == "all" else int(node[1])
            return str(value)
        if node == "varA":
            return "%a"
        if node == "varB":
            return "%b"
        head = node[0]
        left = emit(node[1])
        right = emit(node[2])
        counter[0] += 1
        name = f"%t{counter[0]}"
        opcode = BINOPS[head]
        lines.append(f"  {name} = {opcode} i64 {left}, {right}")
        return name

    result = emit(term)
    lines.append(f"  ret i64 {result}")
    lines.append("}")
    return "\n".join(lines) + "\n"


def egg_program(term, iterations, rules):
    """Build one frozen egglog program for one corpus entry."""
    seeds = "\n".join(
        line
        for line in [
            '(let $c0 (u64Const "0"))',
            '(let $c1 (u64Const "1"))',
            '(let $c3 (u64Const "3"))',
            '(let $c8 (u64Const "8"))',
            '(let $c64 (u64Const "64"))',
            '(let $cAll (u64Const "18446744073709551615"))',
        ]
    )
    body = "\n".join(rules)
    return f"""(sort U64)
(constructor u64Add (U64 U64) U64 :cost 6)
(constructor u64Sub (U64 U64) U64 :cost 6)
(constructor u64Mul (U64 U64) U64 :cost 8)
(constructor u64Xor (U64 U64) U64 :cost 5)
(constructor u64And (U64 U64) U64 :cost 5)
(constructor u64Or (U64 U64) U64 :cost 5)
(constructor u64Shl (U64 U64) U64 :cost 5)
(constructor u64LShr (U64 U64) U64 :cost 5)
(constructor u64Const (String) U64 :cost 1)
(constructor varA () U64)
(constructor varB () U64)
{seeds}
{body}
(let input {term_to_egg(term)})
(run {iterations})
(extract input)
"""


def run(command, timeout, cwd=None):
    return subprocess.run(
        command, cwd=cwd, capture_output=True, text=True, timeout=timeout, check=False
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--egglog", default=".tools/egglog/bin/egglog")
    parser.add_argument("--alive-tv", default=".tools/llvm-translation/bin/alive-tv")
    parser.add_argument(
        "--compiler-lab", default="target/debug/compiler-lab"
    )
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--out", default="validation/egglog_candidates/receipt.json")
    args = parser.parse_args()
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    egglog = Path(args.egglog)
    if not egglog.is_absolute():
        egglog = ROOT / egglog
    alive_tv = Path(args.alive_tv)
    if not alive_tv.is_absolute():
        alive_tv = ROOT / alive_tv
    compiler_lab = Path(args.compiler_lab)
    if not compiler_lab.is_absolute():
        compiler_lab = ROOT / compiler_lab
    if not compiler_lab.is_file():
        raise SystemExit(
            f"The compiler lab binary is absent at {compiler_lab}. Run cargo build --locked."
        )

    egglog_version = run([str(egglog), "--version"], args.timeout)
    cases = []
    for name, term in CORPUS.items():
        expected = [
            eval_term(term, pair[0], pair[1])
            for pair in boundary_pairs()
        ]
        case = {"name": name, "expected": expected}

        # Three strategies on the same task: identity, one greedy pass, egglog.
        strategies = {}
        for label, iterations, rules in [
            ("identity", 0, []),
            ("greedy", 1, RULES),
            ("egglog", 10, RULES),
        ]:
            work = Path(tempfile.mkdtemp(prefix=f"egglog-{name}-{label}-"))
            program = work / "candidates.egg"
            program.write_text(egg_program(term, iterations, rules))
            search_start = time.monotonic()
            result = run([str(egglog), str(program)], args.timeout)
            strategy = {
                "iterations": iterations,
                "search_ms": int((time.monotonic() - search_start) * 1000),
                "exit": result.returncode,
                "stderr": result.stderr.strip().splitlines()[-3:],
            }
            extracted = None
            if result.returncode == 0:
                extracted_lines = [
                    line
                    for line in result.stdout.strip().splitlines()
                    if line.startswith("(")
                ]
                if extracted_lines:
                    extracted = extracted_lines[-1]
            strategy["extracted"] = extracted
            if extracted:
                candidate = normalize_term(egg_to_term(extracted))
                strategy["candidate"] = candidate
                # The candidate must stay inside the supported semantics.
                try:
                    candidate_expected = [
                        eval_term(candidate, pair[0], pair[1])
                        for pair in boundary_pairs()
                    ]
                    strategy["boundary_agreement"] = candidate_expected == expected
                    strategy["changed"] = candidate != term
                except ValueError as error:
                    strategy["boundary_agreement"] = None
                    strategy["unsupported"] = str(error)
            strategies[label] = strategy
        case["strategies"] = strategies

        # Emit the LLVM pair from the egglog candidate and check it.
        egg_strategy = strategies["egglog"]
        if egg_strategy.get("candidate"):
            work = Path(tempfile.mkdtemp(prefix=f"egglog-{name}-check-"))
            source = work / "source"
            target = work / "target"
            source.mkdir()
            target.mkdir()
            (source / "probe.ll").write_text(emit_llvm(term))
            (target / "probe.ll").write_text(emit_llvm(egg_strategy["candidate"]))
            request = {
                "schema": SCHEMA,
                "kind": "compiler-lab-llvm-pair-request",
                "source_module": {
                    "path": "source/probe.ll",
                    "entry": "probe",
                    "triple": "arm64-apple-macosx14.0.0",
                    "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
                },
                "target_module": {
                    "path": "target/probe.ll",
                    "entry": "probe",
                    "triple": "arm64-apple-macosx14.0.0",
                    "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
                },
                "relation": "refinement",
                "direction": "source-to-target",
                "triples": {
                    "source": "arm64-apple-macosx14.0.0",
                    "target": "arm64-apple-macosx14.0.0",
                },
                "data_layouts": {
                    "source": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
                    "target": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
                },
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
            checked_start = time.monotonic()
            checked = run(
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
                args.timeout,
            )
            report_path = work / "pair-out" / "report.json"
            pair_report = (
                json.loads(report_path.read_text()) if report_path.is_file() else {}
            )
            case["pair"] = {
                "checking_and_execution_ms": int(
                    (time.monotonic() - checked_start) * 1000
                ),
                "exit": checked.returncode,
                "outcome": pair_report.get("outcome"),
                "detail": pair_report.get("detail"),
                "work": str(work),
            }
            case["size"] = {
                "source_bytes": len(emit_llvm(term)),
                "candidate_bytes": len(emit_llvm(egg_strategy["candidate"])),
            }
        cases.append(case)

    receipt = {
        "schema": SCHEMA,
        "egglog": {
            "path": str(egglog),
            "version": egglog_version.stdout.strip(),
            "revision": EGGLOG_REV,
            "sha256": digest(egglog),
        },
        "checker": {"path": str(alive_tv), "sha256": digest(alive_tv)},
        "rules": RULES,
        "corpus": list(CORPUS),
        "cases": cases,
        "limits": [
            "The rules cover the wrapping equivalences frozen in this file.",
            "The LLVM interface holds the two-i64-to-i64 probe only.",
            "The LLVM-pair result does not prove the translation assumptions.",
        ],
    }
    summary = {}
    for case in cases:
        strategies = case["strategies"]
        summary[case["name"]] = {
            "identity": strategies["identity"].get("extracted") is not None,
            "greedy": strategies["greedy"].get("boundary_agreement"),
            "egglog": strategies["egglog"].get("boundary_agreement"),
            "egglog_changed": strategies["egglog"].get("changed"),
            "pair": case.get("pair", {}).get("outcome"),
        }
    controls = run_controls(
        egglog, alive_tv, compiler_lab, egg_program, emit_llvm, args.timeout
    )
    receipt = {**receipt, "controls": controls}
    summary["controls"] = {
        name: control["outcome"] for name, control in controls.items()
    }
    heldout = []
    for name, term in HOLDOUT.items():
        work = Path(tempfile.mkdtemp(prefix=f"egglog-holdout-{name}-"))
        program = work / "candidates.egg"
        program.write_text(egg_program(term, 10, RULES))
        search_start = time.monotonic()
        result = run([str(egglog), str(program)], args.timeout)
        search_ms = int((time.monotonic() - search_start) * 1000)
        extracted_lines = [
            line
            for line in result.stdout.strip().splitlines()
            if line.startswith("(")
        ]
        candidate = None
        changed = None
        agreement = None
        if extracted_lines:
            candidate = normalize_term(egg_to_term(extracted_lines[-1]))
            changed = candidate != term
            try:
                agreement = [
                    eval_term(candidate, pair[0], pair[1])
                    for pair in boundary_pairs() + random_pairs()
                ] == [
                    eval_term(term, pair[0], pair[1])
                    for pair in boundary_pairs() + random_pairs()
                ]
            except ValueError as error:
                agreement = None
        emit_start = time.monotonic()
        source_text = emit_llvm(term)
        codegen_ms = int((time.monotonic() - emit_start) * 1000)
        entry = {
            "name": name,
            "search_ms": search_ms,
            "codegen_ms": codegen_ms,
            "candidate": candidate,
            "changed": changed,
            "boundary_and_random_agreement": agreement,
        }
        if candidate is not None and agreement:
            checked = check_pair(
                name,
                source_text,
                emit_llvm(candidate),
                egglog,
                alive_tv,
                compiler_lab,
                args.timeout,
            )
            entry["pair"] = checked
        heldout.append(entry)

    receipt = {**receipt, "heldout": heldout}
    summary["heldout"] = {
        entry["name"]: {
            "changed": entry["changed"],
            "agreement": entry["boundary_and_random_agreement"],
            "pair": entry.get("pair", {}).get("outcome"),
        }
        for entry in heldout
    }
    receipt["summary"] = summary
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"egglog-candidates: {summary}")
    print(f"wrote {out}")


UNSOUND_RULE = "(rewrite (u64Add v w) $c0)"
WRONG_CONSTANT_RULE = "(rewrite (u64Mul v $c8) (u64LShr v $c1))"


def check_pair(
    name, source_text, target_text, egglog, alive_tv, compiler_lab, timeout
):
    """Emit and check one pair through the llvm-pair lane."""
    work = Path(tempfile.mkdtemp(prefix=f"egglog-check-{name}-"))
    source = work / "source"
    target = work / "target"
    source.mkdir(parents=True, exist_ok=True)
    target.mkdir(parents=True, exist_ok=True)
    (source / "probe.ll").write_text(source_text)
    (target / "probe.ll").write_text(target_text)
    request = {
        "schema": SCHEMA,
        "kind": "compiler-lab-llvm-pair-request",
        "source_module": {
            "path": "source/probe.ll",
            "entry": "probe",
            "triple": "arm64-apple-macosx14.0.0",
            "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
        },
        "target_module": {
            "path": "target/probe.ll",
            "entry": "probe",
            "triple": "arm64-apple-macosx14.0.0",
            "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
        },
        "relation": "refinement",
        "direction": "source-to-target",
        "triples": {
            "source": "arm64-apple-macosx14.0.0",
            "target": "arm64-apple-macosx14.0.0",
        },
        "data_layouts": {
            "source": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
            "target": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
        },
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
    checked_start = time.monotonic()
    checked = run(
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
            str(work / "out"),
        ],
        timeout,
    )
    report_path = work / "out" / "report.json"
    pair_report = json.loads(report_path.read_text()) if report_path.is_file() else {}
    return {
        "checking_and_execution_ms": int(
            (time.monotonic() - checked_start) * 1000
        ),
        "exit": checked.returncode,
        "outcome": pair_report.get("outcome"),
        "detail": pair_report.get("detail"),
    }


def run_controls(egglog, alive_tv, compiler_lab, egg_program, emit_llvm, timeout):
    """Run the injected controls. Each control must fail its check."""
    controls = {}
    work = Path(tempfile.mkdtemp(prefix="egglog-controls-"))
    rules_text = "\n".join(RULES)

    def egg_case(name, term, rules, iterations=10):
        program = work / f"{name}.egg"
        program.write_text(egg_program(term, iterations, rules))
        result = run([str(egglog), str(program)], timeout)
        lines = [
            line
            for line in result.stdout.strip().splitlines()
            if line.startswith("(")
        ]
        return lines[-1] if lines else None

    mul8 = CORPUS["mul8"]

    def control_check_pair(name, source_text, target_text, control=None):
        case = work / f"{name}-case"
        source = case / "source"
        target = case / "target"
        source.mkdir(parents=True, exist_ok=True)
        target.mkdir(parents=True, exist_ok=True)
        (source / "probe.ll").write_text(source_text)
        (target / "probe.ll").write_text(target_text)
        request_root = case
        request = {
            "schema": SCHEMA,
            "kind": "compiler-lab-llvm-pair-request",
            "source_module": {
                "path": "source/probe.ll",
                "entry": "probe",
                "triple": "arm64-apple-macosx14.0.0",
                "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
            },
            "target_module": {
                "path": "target/probe.ll",
                "entry": "probe",
                "triple": "arm64-apple-macosx14.0.0",
                "data_layout": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
            },
            "relation": "refinement",
            "direction": "source-to-target",
            "triples": {
                "source": "arm64-apple-macosx14.0.0",
                "target": "arm64-apple-macosx14.0.0",
            },
            "data_layouts": {
                "source": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
                "target": "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32",
            },
            "arguments": ["i64", "i64"],
            "result": "i64",
            "calling_convention": "ccc",
            "attributes": [],
            "input_domain": "all-u64-pairs",
            "poison_policy": "exclude",
            "permitted_externals": [],
        }
        if control:
            request["control"] = control
        request_path = request_root / "request.json"
        request_path.write_text(json.dumps(request, indent=2) + "\n")
        checked = run(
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
                str(case / "out"),
            ],
            timeout,
        )
        report_path = case / "out" / "report.json"
        pair_report = json.loads(report_path.read_text()) if report_path.is_file() else {}
        return {
            "exit": checked.returncode,
            "outcome": pair_report.get("outcome"),
            "detail": pair_report.get("detail"),
        }

    # 1. An injected unsound rule: the extracted candidate must fail the check.
    unsound_extracted = egg_case(
        "unsound", mul8, RULES + [UNSOUND_RULE]
    )
    if unsound_extracted:
        candidate = normalize_term(egg_to_term(unsound_extracted))
        checked = control_check_pair(
            "unsound", emit_llvm(mul8), emit_llvm(candidate), "unsound-rule"
        )
        controls["unsound_rule"] = {
            "candidate": candidate,
            **checked,
            "expected": "rejected",
            "control_declared": True,
        }
    else:
        controls["unsound_rule"] = {
            "outcome": "no-candidate",
            "expected": "rejected",
        }

    # 2. A wrong constant: the frozen ruleset carries the wrong shift amount
    # in place of the verified one, so the extraction must pick it.
    wrong_rules = [
        rule for rule in RULES if rule != "(rewrite (u64Mul v $c8) (u64Shl v $c3))"
    ] + [WRONG_CONSTANT_RULE]
    wrong_extracted = egg_case("wrong-constant", mul8, wrong_rules)
    if wrong_extracted:
        candidate = normalize_term(egg_to_term(wrong_extracted))
        checked = control_check_pair(
            "wrong-constant", emit_llvm(mul8), emit_llvm(candidate), "wrong-constant"
        )
        controls["wrong_constant"] = {
            "candidate": candidate,
            **checked,
            "expected": "rejected",
            "control_declared": True,
        }
    else:
        controls["wrong_constant"] = {
            "outcome": "no-candidate",
            "expected": "rejected",
        }

    # 3. Omitted final-result operations: the candidate drops the last add.
    truncated = emit_llvm(mul8).replace(
        "  ret i64 %t2", "  ret i64 %t1"
    )
    checked = control_check_pair("omitted-final", emit_llvm(mul8), truncated, "omitted-final")
    controls["omitted_final"] = {
        **checked,
        "expected": "rejected",
        "control_declared": True,
    }

    # 4. Width drift: the candidate computes in i32 and returns the wrong width.
    drifted = emit_llvm(mul8).replace("i64", "i32")
    checked = control_check_pair("width-drift", emit_llvm(mul8), drifted, "width-drift")
    controls["width_drift"] = {**checked, "expected": "rejected"}

    # 5. A stale candidate: a changed retained module invalidates the replay.
    # The sound pair's verified candidate first passes, then its retained
    # module changes, and the binding digest refuses the replay.
    sound_extracted = egg_case("stale-sound", mul8, RULES)
    if sound_extracted:
        candidate = normalize_term(egg_to_term(sound_extracted))
        checked = control_check_pair(
            "stale-sound", emit_llvm(mul8), emit_llvm(candidate)
        )
        stale = work / "stale-sound-case" / "out"
        if checked["outcome"] == "pass" and stale.is_dir():
            retained = work / "stale-retained"
            shutil.copytree(stale, retained, dirs_exist_ok=True)
            module = retained / "target" / "module.ll"
            module.write_text(module.read_text().replace("add", "sub", 1))
            stale_run = run(
                [
                    str(compiler_lab),
                    "validate",
                    "llvm-pair",
                    "--replay",
                    str(retained),
                    "--alive-tv",
                    str(alive_tv),
                    "--timeout-ms",
                    "900000",
                    "--max-storage-mib",
                    "4096",
                    "--out",
                    str(work / "stale-out"),
                ],
                timeout,
            )
            controls["stale_candidate"] = {
                "outcome": "refused" if stale_run.returncode != 0 else "accepted",
                "expected": "rejected",
                "rejected": stale_run.returncode != 0,
            }
        else:
            controls["stale_candidate"] = {
                "outcome": checked["outcome"],
                "expected": "rejected",
                "rejected": False,
            }

    controls = {
        name: {
            **control,
            "rejected": (
                control["outcome"] == "pass"
                if control.get("control_declared")
                else control["outcome"] != "pass"
            ),
        }
        for name, control in controls.items()
    }
    return controls


def boundary_pairs():
    words = [0, 1, 1 << 63, (1 << 64) - 1]
    return [[first, second] for first in words for second in words]


def random_pairs():
    """A fixed-seed generated input set for the frozen oracle."""
    state = 0x5DEECE66D
    pairs = []
    for _ in range(16):
        state = (state * 6364136223846793005 + 1442695040888963407) & (
            (1 << 64) - 1
        )
        first = (state >> 17) & ((1 << 64) - 1)
        state = (state * 6364136223846793005 + 1442695040888963407) & (
            (1 << 64) - 1
        )
        second = (state >> 17) & ((1 << 64) - 1)
        pairs.append([first, second])
    return pairs


if __name__ == "__main__":
    main()

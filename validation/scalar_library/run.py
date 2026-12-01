"""Compare total prefix bytes on fixed scalar splits.

Run from the repository root with python3 -m validation.scalar_library.run.
Optional tool arguments each take an executable path and its trusted SHA-256.
Only Stitch and Babble invocations can produce learned-library results.
"""

import argparse
from dataclasses import asdict
from pathlib import Path

from validation.egglog_candidates.run import CORPUS, HOLDOUT
from validation.scalar_library.model import (
    ENCODING, OPS, SEMANTICS, WORD, Definition, canonical, definition_bytes, expand,
    freeze_library, from_egg, program_bytes, replay, require, sha, validate,
)
from validation.scalar_library.producers import BABBLE, STITCH, discover
from validation.scalar_library.proof import Tool, check

A, B = ("input", 0), ("input", 1)
P, Q = ("param", 0), ("param", 1)


def word(value):
    return ("const", value)


def repeat(term):
    return ("u64Xor", ("u64Mul", ("u64Add", term, word(17)), word(8)), word(31))


def entry(name, family, term):
    return {"id": name, "family": family, "term": term}


def training():
    original = tuple(entry(name, f"egglog-{name}", from_egg(term))
                     for name, term in CORPUS.items())
    return original + (
        entry("add-left", "repeat-add", ("u64Add", repeat(A), B)),
        entry("add-right", "repeat-add", ("u64Add", A, repeat(B))),
        entry("mul-left", "repeat-mul", ("u64Mul", repeat(B), A)),
        entry("mul-right", "repeat-mul", ("u64Mul", B, repeat(A))),
    )


def holdout():
    original = tuple(entry(name, f"egglog-{name}", from_egg(term))
                     for name, term in HOLDOUT.items())
    return original + (
        entry("and-left", "repeat-and", ("u64And", repeat(A), B)),
        entry("and-right", "repeat-and", ("u64And", B, repeat(B))),
        entry("sub-left", "repeat-sub", ("u64Sub", repeat(B), A)),
        entry("sub-both", "repeat-sub", ("u64Sub", repeat(A), repeat(B))),
    )


def score(entries, library, programs, directory, tools=()):
    """Retain raw costs even when the checked total is not available."""
    require(len(entries) == len(programs), "Program count differs from split")
    library = freeze_library(library)
    records = []
    for index, definition in enumerate(library):
        data = definition_bytes(index, definition)
        records.append({**asdict(definition), "index": index, "bytes": len(data), "sha256": sha(data)})
    definition_total = sum(row["bytes"] for row in records)
    rows = []
    for index, (entry, program) in enumerate(zip(entries, programs)):
        source = entry["term"]
        validate(source)
        expanded = expand(program, library)
        bare, encoded = program_bytes(source), program_bytes(program)
        row = {**entry, "program": program, "expanded": expanded, "program_bytes": len(encoded),
               "program_sha256": sha(encoded), "baseline_bytes": len(bare), "semantic": "exact"}
        if source != expanded:
            pair_dir = directory / f"pair-{index}"
            directory.mkdir(parents=True, exist_ok=True)
            row["pair"] = {**check(source, expanded, pair_dir, tools), "directory": pair_dir.name}
            row["semantic"] = row["pair"]["state"]
        rows.append(row)
    baseline = sum(row["baseline_bytes"] for row in rows)
    program_total = sum(row["program_bytes"] for row in rows)
    total = definition_total + program_total
    delta = baseline - total
    checked = all(row["semantic"] in ("exact", "proved") for row in rows)
    return {
        "split_sha256": sha(canonical(entries)), "definitions": records, "programs": rows,
        "definition_bytes": definition_total, "program_bytes": program_total, "total_bytes": total,
        "baseline_bytes": baseline, "bytes_saved": delta,
        "cost_outcome": "win" if delta > 0 else "tie" if delta == 0 else "loss",
        "checked_total_bytes": total if checked else None,
        "checked_win": checked and delta > 0,
    }


def helper(body, arity=1):
    return Definition((WORD,) * arity, WORD, (), body)


def controls(test, directory, tools=()):
    # These hand-authored libraries test accounting and the semantic gate.
    # They never represent the output of either discovery tool.
    repeated = (helper(repeat(P)),)
    expensive = (helper(("u64Add", P, word(17))),)
    short = tuple(entry(f"short-{i}", "single-addition", ("u64Add", term, word(17)))
                  for i, term in enumerate((A, B, word(4))))
    short_calls = (("call", 0, A), ("call", 0, B), ("call", 0, word(4)))
    sub = (entry("sub", "ordered-subtraction", ("u64Sub", A, B)),)
    add = (entry("add", "commuted-addition", ("u64Add", A, B)),)
    results = {
        "fixed-repeat": score(test, repeated, tuple(replay(row["term"], repeated) for row in test),
                              directory / "fixed-repeat"),
        "expensive-helper": score(short[:1], expensive, short_calls[:1], directory / "expensive-helper"),
        "tie": score(short, expensive, short_calls, directory / "tie"),
        "wrong-subtraction": score(sub, (helper(("u64Sub", Q, P), 2),), (("call", 0, A, B),),
                                   directory / "wrong-subtraction", tools),
        "inconclusive-pair": score(add, (helper(("u64Add", Q, P), 2),), (("call", 0, A, B),),
                                    directory / "inconclusive-pair"),
    }
    return {name: {"origin": "hand-authored-control", "learning_credit": False, **result}
            for name, result in results.items()}


def run(out, stitch=None, babble=None, compiler_lab=None, alive_tv=None):
    out = out.resolve()
    out.mkdir(parents=True)
    train = training()
    fits = [(spec, *discover(spec, train, pin, out / spec.name))
            for spec, pin in ((STITCH, stitch), (BABBLE, babble))]
    # Open the holdout only after each available producer writes its frozen receipt.
    test = holdout()
    require(not ({row["family"] for row in train} & {row["family"] for row in test}),
            "Structural families overlap")
    require(not ({row["term"] for row in train} & {row["term"] for row in test}),
            "Training and holdout terms overlap")
    tools = ()
    checker = {"state": "unavailable"}
    if compiler_lab and alive_tv:
        try:
            tools = tuple(Tool.from_pin(pin) for pin in (compiler_lab, alive_tv))
            checker = {"state": "supplied", "compiler_lab": tools[0].identity(),
                       "alive_tv": tools[1].identity()}
        except (OSError, ValueError) as error:
            checker["detail"] = str(error)
    else:
        checker["detail"] = "Supply both --compiler-lab and --alive-tv pins to check LLVM pairs"
    comparisons = {"no-library": {"state": "baseline", "learning_credit": False}}
    for split, entries in (("train", train), ("holdout", test)):
        comparisons["no-library"][split] = score(entries, (), tuple(row["term"] for row in entries),
                                                  out / "no-library" / split)
    for spec, frozen, status in fits:
        comparisons[spec.name] = status
        status["learning_credit"] = False
        if frozen is None:
            continue
        directory = out / spec.name
        require(sha((directory / "frozen.json").read_bytes()) == frozen.sha256, "Frozen library changed")
        status["train"] = score(train, frozen.definitions, frozen.programs, directory / "train", tools)
        candidates = tuple(replay(row["term"], frozen.definitions, spec == BABBLE) for row in test)
        status["holdout"] = score(test, frozen.definitions, candidates, directory / "holdout", tools)
        status["learning_credit"] = bool(frozen.definitions and
                                         status["train"]["checked_total_bytes"] is not None and
                                         status["holdout"]["checked_win"])
    report = {
        "schema": 1, "kind": "scalar-library-comparison", "encoding": ENCODING,
        "semantics": SEMANTICS, "grammar": {"type": WORD, "arguments": [WORD, WORD], "ops": OPS},
        "checker": checker, "comparisons": comparisons, "controls": controls(test, out / "controls", tools),
    }
    (out / "report.json").write_bytes(canonical(report) + b"\n")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="New output directory")
    for flag in ("stitch", "babble", "compiler-lab", "alive-tv"):
        parser.add_argument(f"--{flag}", nargs=2, metavar=("PATH", "SHA256"))
    args = parser.parse_args()
    try:
        report = run(**vars(args))
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
    for name, status in report["comparisons"].items():
        if "holdout" in status:
            row = status["holdout"]
            print(f"{name}: {row['total_bytes']} holdout bytes ({row['cost_outcome']})"
                  f". Checked total: {row['checked_total_bytes']}")
        else:
            print(f"{name}: {status['state']} ({status['detail']})")


if __name__ == "__main__":
    main()

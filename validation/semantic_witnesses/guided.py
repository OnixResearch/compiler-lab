"""Check the seed 1 guided corpus with both witness readers."""

import argparse
import json
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[2]


def read_json(path):
    return json.loads(path.read_text())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lab", type=Path, default=ROOT / "target/debug/compiler-lab")
    parser.add_argument(
        "--witnesses", type=Path, default=ROOT / "target/debug/examples/semantic_witnesses"
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir()
    guided = out / "guided"
    lab = args.lab.resolve()
    subprocess.run(
        [lab, "guided", "--cases", "1", "--seed", "1", "--size", "24",
         "--generation", "scalar-v2", "--retention", "semantic", "--budget", "512",
         "--out", guided],
        cwd=ROOT, check=True,
    )
    parent = guided / "corpus/case-000000"
    saved = (parent / "case.json").read_bytes()
    legacy = (parent / "semantic.json").read_bytes()
    subprocess.run(
        [lab, "validate", "semantic-coverage", "--replay", parent, "--out", out / "legacy"],
        cwd=ROOT, check=True,
    )
    execution = out / "execution"
    process = subprocess.run(
        [args.witnesses.resolve(), "run", "--case", parent / "case.json", "--out", execution,
         "--search-budget", "512", "--backend", "rustc-o3"],
        cwd=ROOT, check=False,
    )
    record = read_json(execution / "bundle.json")["record"]
    report = read_json(execution / "backend.json")
    coverage = record["coverage"]
    branch = {"kind": "branch_taken", "step": 5}
    assert record["parent"] == json.loads(saved)
    assert [65, 12297829382473034410] in record["parent"]["inputs"]
    assert len(record["parent"]["inputs"]) == coverage["baseline_evaluations"] == 128
    assert branch in coverage["baseline_targets"]
    assert branch not in coverage["unresolved"]
    assert all(branch not in row["gains"] for row in coverage["witnesses"])
    assert (parent / "case.json").read_bytes() == saved
    assert (parent / "semantic.json").read_bytes() == legacy
    expected = (0, "agreement") if record["batch"] else (2, "no_selected_rows")
    assert (process.returncode, report["observations"][0]["outcome"]) == expected


if __name__ == "__main__":
    main()

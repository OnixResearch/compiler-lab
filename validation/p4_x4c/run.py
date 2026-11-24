#!/usr/bin/env python3
"""Run the pinned x4c P4-to-Rust pilot against an authored oracle."""

import argparse
import hashlib
import json
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCHEMA = 1


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(command, timeout, cwd=None):
    return subprocess.run(
        command,
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--x4c", default=".tools/x4c/bin/x4c")
    parser.add_argument("--cargo", default="cargo")
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument(
        "--out", default="validation/p4_x4c/receipt.json"
    )
    args = parser.parse_args()
    lane = Path(__file__).resolve().parent
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    x4c = Path(args.x4c)
    if not x4c.is_absolute():
        x4c = ROOT / x4c
    harness = lane / "harness"
    work = ROOT / "runs" / "p4-x4c"
    work.mkdir(parents=True, exist_ok=True)

    version = run([str(x4c), "--version"], args.timeout)
    fixture = lane / "fixture.p4"
    mutant_source = lane / "fixture-mutant.p4"

    def compile(source, target):
        result = run([str(x4c), "-o", str(target), str(source)], args.timeout)
        return {
            "exit": result.returncode,
            "stderr": result.stderr.strip().splitlines()[-4:],
        }

    def oracle(mode=None):
        command = [args.cargo, "run", "--quiet", "--release"]
        if mode:
            command += ["--", mode]
        result = run(command, args.timeout, cwd=harness)
        return {
            "exit": result.returncode,
            "stdout": result.stdout.strip().splitlines(),
            "stderr": result.stderr.strip().splitlines()[-4:],
        }

    generated = work / "generated.rs"
    compile_real = compile(fixture, generated)

    results = {"compile": compile_real}
    oracle_real = {"outcome": "unavailable"}
    if compile_real["exit"] == 0 and generated.is_file():
        shutil.copy(generated, harness / "src" / "gen.rs")
        results["generated"] = {
            "path": str(generated.relative_to(ROOT)),
            "sha256": digest(generated),
        }
        run_real = oracle()
        results["oracle"] = run_real
        oracle_real = {
            "outcome": "accepted"
            if run_real["exit"] == 0 and "oracle ok" in run_real["stdout"]
            else "rejected",
        }
    results["oracle"] = results.get("oracle", {})
    results["outcome"] = oracle_real["outcome"]

    table = {"outcome": "unavailable"}
    if generated.is_file():
        run_table = oracle("table")
        table = {
            "outcome": "accepted"
            if run_table["exit"] == 0 and "table ok" in run_table["stdout"]
            else "rejected",
            "stdout": run_table["stdout"],
        }

    unknown_action = {"outcome": "unavailable"}
    if generated.is_file():
        run_unknown = oracle("unknown-action")
        unknown_action = {
            "outcome": "panic" if run_unknown["exit"] != 0 else "returned",
            "stderr": run_unknown["stderr"],
        }

    management = {"outcome": "unavailable"}
    if generated.is_file():
        run_mgmt = oracle("management")
        management = {
            "outcome": "accepted"
            if run_mgmt["exit"] == 0 and "management ok" in run_mgmt["stdout"]
            else "rejected",
            "stdout": run_mgmt["stdout"],
        }

    malformed = {"outcome": "unavailable"}
    if generated.is_file():
        run_malformed = oracle("malformed")
        malformed = {
            "outcome": "panic" if run_malformed["exit"] != 0 else "returned",
            "exit": run_malformed["exit"],
            "stderr": run_malformed["stderr"],
        }
        shutil.copy(generated, harness / "src" / "gen.rs")

    generated_mutant = work / "generated-mutant.rs"
    compile_mutant = compile(mutant_source, generated_mutant)
    results["mutant"] = {"compile": compile_mutant}
    mutant = {"outcome": "unavailable"}
    if compile_mutant["exit"] == 0 and generated_mutant.is_file():
        shutil.copy(generated_mutant, harness / "src" / "gen.rs")
        run_mutant = oracle()
        results["mutant"]["oracle"] = run_mutant
        mutant = {
            "outcome": "rejected"
            if run_mutant["exit"] != 0
            else "accepted",
            "sha256": digest(generated_mutant),
        }
        shutil.copy(generated, harness / "src" / "gen.rs")

    receipt = {
        "schema": SCHEMA,
        "compiler": {
            "path": str(x4c.relative_to(ROOT)) if x4c.is_relative_to(ROOT) else str(x4c),
            "version": version.stdout.strip(),
            "sha256": digest(x4c),
        },
        "revision": "89b725ca3d534089675ef59f1606882218b6a3c8",
        "fixture": {"path": str(fixture.relative_to(ROOT)), "sha256": digest(fixture)},
        "results": results,
        "malformed": malformed,
        "mutant": mutant,
        "table": table,
        "unknown_action": unknown_action,
        "management": management,
        "summary": {
            "compile": compile_real["exit"] == 0,
            "oracle": oracle_real["outcome"],
            "malformed": malformed["outcome"],
            "mutant": mutant["outcome"],
            "table": table["outcome"],
            "unknown_action": unknown_action["outcome"],
            "management": management["outcome"],
        },
        "limits": [
            "The fixture covers three ports, one table, and one 16-byte packet.",
            "A truncated packet panics inside the p4rs runtime.",
            "An unknown action id panics the generated pipeline.",
            "An unknown table id is ignored with a printed warning.",
            "The lane claims this subset only.",
        ],
    }
    summary = receipt["summary"]
    receipt["summary"]["status"] = (
        "pass"
        if summary["compile"]
        and summary["oracle"] == "accepted"
        and summary["malformed"] == "panic"
        and summary["mutant"] == "rejected"
        and summary["table"] == "accepted"
        and summary["unknown_action"] == "panic"
        and summary["management"] == "accepted"
        else "fail"
    )
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"p4-x4c: {summary}")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()

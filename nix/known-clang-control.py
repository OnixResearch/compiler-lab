#!/usr/bin/env python3
"""Check LLVM #124387 with a fixed witness, not a generated case."""

import argparse
import json
import pathlib
import subprocess

# Derived from https://github.com/llvm/llvm-project/issues/124387.
# The tested execution calls g(0), gives h = -1, and prints 1 - 1 - 1.
SOURCE = """\
#include <stdio.h>

int a, b;
void c(signed char d) { a = d; }
int e(int d) { return d < 0; }
int f(void) { return b ? 0 : 1; }

int g(int d) {
    int h = 0;
    if (3 + d)
        h = f() - 1 - 1;
    return e(h) + h + h;
}

int main(void) {
    c(g(0));
    printf("%d\\n", a);
}
"""
EXPECTED = -1


def invoke(command):
    try:
        process = subprocess.run(command, capture_output=True, text=True, timeout=60)
        return {"command": command, "exit_code": process.returncode,
                "stdout": process.stdout, "stderr": process.stderr}
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"command": command, "error": str(error)}


def probe(compiler, source, binary, optimization):
    build = invoke([compiler, "-std=c11", optimization, str(source), "-o", str(binary)])
    record = {"optimization": optimization, "build": build, "value": None}
    if build.get("exit_code") == 0:
        run = invoke([str(binary)])
        record["run"] = run
        if run.get("exit_code") == 0:
            try:
                record["value"] = int(run["stdout"])
            except ValueError:
                pass
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--affected", required=True, help="Path to Clang 19.1.7")
    parser.add_argument("--fixed", required=True, help="Path to Clang 20.1.8")
    parser.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    source = out / "llvm-124387.c"
    source.write_text(SOURCE)
    report = {"schema": 1, "kind": "fixed-source-witness", "issue": 124387,
              "expected": EXPECTED, "compilers": {}}
    for label, compiler, version in [("affected", args.affected, "19.1.7"),
                                     ("fixed", args.fixed, "20.1.8")]:
        identity = invoke([compiler, "--version"])
        record = {"identity": identity, "expected_version": version, "runs": {}}
        report["compilers"][label] = record
        record["version_matches"] = (
            identity.get("exit_code") == 0
            and identity["stdout"].split()[:3] == ["clang", "version", version]
        )
        for optimization in ("-O0", "-O2"):
            record["runs"][optimization] = probe(compiler, source, out / f"{label}{optimization}", optimization)
    affected, fixed = (report["compilers"][label] for label in ("affected", "fixed"))
    affected_o2 = affected["runs"]["-O2"]["value"]
    caught = (affected["version_matches"] and fixed["version_matches"]
              and affected["runs"]["-O0"]["value"] == EXPECTED
              and all(run["value"] == EXPECTED for run in fixed["runs"].values())
              and affected_o2 is not None and affected_o2 != EXPECTED)
    report["cases_to_detection"] = 1 if caught else None
    report["outcome"] = "pass" if caught else "fail"
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"LLVM #124387: {report['outcome']}. Report: {out / 'report.json'}")
    return 0 if caught else 1


if __name__ == "__main__":
    raise SystemExit(main())

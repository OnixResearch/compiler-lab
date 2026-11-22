#!/usr/bin/env python3
"""Check LLVM #124387 with a fixed witness and optional generated cases."""

import argparse
import json
import pathlib
import random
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

# A case selects one bit from two runtime inputs. Its even bias keeps the
# negative result in the signed byte range before the cast.
RUNTIME_BIASES = range(2, 65, 2)
RUNTIME_SHAPES = 64 * len(RUNTIME_BIASES)
RUNTIME_SOURCE = """\
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int input_word, result_word;

void store(int8_t x) {
    result_word = x;
}

int negative(int x) {
    return x < 0;
}

int zero(void) {
    return input_word == 0;
}

int bounded(int gate) {
    int h = 0;
    if (gate != -3) {
        h = zero() - BIAS;
    }
    return negative(h) + h + h;
}

__attribute__((noinline)) int generated(uint64_t a, uint64_t b) {
    input_word = (int)(((a ^ b) >> INPUT_BIT) & 1);
    store((int8_t)bounded(0));
    return result_word;
}

int main(int argc, char **argv) {
    if (argc < 3 || (argc - 1) % 2 != 0) {
        return 2;
    }
    for (int i = 1; i < argc; i += 2) {
        uint64_t a = strtoull(argv[i], NULL, 10);
        uint64_t b = strtoull(argv[i + 1], NULL, 10);
        printf("%d\\n", generated(a, b));
    }
    return 0;
}
"""


def invoke(command):
    try:
        process = subprocess.run(command, capture_output=True, text=True, timeout=60)
        return {"command": command, "exit_code": process.returncode,
                "stdout": process.stdout, "stderr": process.stderr}
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"command": command, "error": str(error)}


def probe(compiler, source, binary, optimization, arguments=()):
    build = invoke([compiler, "-std=c11", optimization, str(source), "-o", str(binary)])
    record = {"optimization": optimization, "build": build}
    if build.get("exit_code") == 0:
        record["run"] = invoke([str(binary), *arguments])
    return record


def output_values(record, count):
    run = record.get("run", {})
    if run.get("exit_code") != 0:
        return None
    try:
        values = [int(word) for word in run["stdout"].split()]
    except ValueError:
        return None
    return values if len(values) == count else None


def runtime_inputs(rng, bit):
    pivot = 1 << bit
    mask = (1 << 64) - 1
    # Both inputs can change the selected bit. The all-ones word also tests
    # bits outside the selector, which must not change the result.
    return [(0, 0), (0, pivot), (pivot, 0), (pivot, pivot),
            (0, mask), (mask, 0), (mask, mask), (mask, mask ^ pivot)] + [
                (rng.getrandbits(64), rng.getrandbits(64)) for _ in range(8)
            ]


def runtime_campaign(args, out, versions_match):
    rng = random.Random(args.seed)
    shapes = rng.sample(range(RUNTIME_SHAPES), args.runtime_cases)
    profiles = [("affected-O0", args.affected, "-O0"),
                ("affected-O2", args.affected, "-O2"),
                ("fixed-O2", args.fixed, "-O2")]
    cases = []
    for number, shape in enumerate(shapes, 1):
        bit, bias_index = divmod(shape, len(RUNTIME_BIASES))
        bias = RUNTIME_BIASES[bias_index]
        directory = out / f"case-{number:06}"
        directory.mkdir(parents=True)
        source = directory / "case.c"
        source.write_text(f"#define INPUT_BIT {bit}\n#define BIAS {bias}\n\n" + RUNTIME_SOURCE)
        inputs = runtime_inputs(rng, bit)
        # h is always negative at the entry point. The return value is 2*h + 1.
        expected = [3 - 2 * bias - 2 * (((a ^ b) >> bit) & 1) for a, b in inputs]
        arguments = [str(word) for pair in inputs for word in pair]
        runs = {}
        for name, compiler, optimization in profiles:
            record = probe(compiler, source, directory / name, optimization, arguments)
            record["values"] = output_values(record, len(expected))
            runs[name] = record
        controls_match = (runs["affected-O0"]["values"] == expected
                          and runs["fixed-O2"]["values"] == expected)
        actual = runs["affected-O2"]["values"]
        mismatches = None if actual is None else [
            {"input": pair, "expected": want, "actual": got}
            for pair, want, got in zip(inputs, expected, actual) if want != got
        ]
        cases.append({"case": number, "bit": bit, "bias": bias, "inputs": inputs,
                      "expected": expected, "runs": runs, "controls_match": controls_match,
                      "mismatches": mismatches,
                      "detected": versions_match and controls_match and bool(mismatches)})
    detected = [case["case"] for case in cases if case["detected"]]
    valid = versions_match and all(case["controls_match"] and case["mismatches"] is not None
                                   for case in cases)
    return {"kind": "generated-runtime-helper", "seed": args.seed, "cases": cases,
            "detecting_cases": len(detected), "cases_to_detection": detected[0] if detected else None,
            "outcome": "pass" if valid and detected else "fail"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--affected", required=True, help="Path to Clang 19.1.7")
    parser.add_argument("--fixed", required=True, help="Path to Clang 20.1.8")
    parser.add_argument("--runtime-cases", type=int, help="Number of distinct runtime helper cases")
    parser.add_argument("--seed", type=int, default=1, help="Seed for the runtime helper cases")
    parser.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()
    if args.runtime_cases is not None and not 1 <= args.runtime_cases <= RUNTIME_SHAPES:
        parser.error(f"--runtime-cases must be in 1..={RUNTIME_SHAPES}")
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
            run = probe(compiler, source, out / f"{label}{optimization}", optimization)
            values = output_values(run, 1)
            run["value"] = values[0] if values is not None else None
            record["runs"][optimization] = run
    affected, fixed = (report["compilers"][label] for label in ("affected", "fixed"))
    affected_o2 = affected["runs"]["-O2"]["value"]
    versions_match = affected["version_matches"] and fixed["version_matches"]
    caught = (versions_match
              and affected["runs"]["-O0"]["value"] == EXPECTED
              and all(run["value"] == EXPECTED for run in fixed["runs"].values())
              and affected_o2 is not None and affected_o2 != EXPECTED)
    report["cases_to_detection"] = 1 if caught else None
    if args.runtime_cases is not None:
        report["fixed_source_outcome"] = "pass" if caught else "fail"
        runtime = runtime_campaign(args, out / "runtime", versions_match)
        report["runtime_family"] = runtime
        caught = caught and runtime["outcome"] == "pass"
        print(f"Runtime cases with a mismatch: {runtime['detecting_cases']}/{args.runtime_cases}")
    report["outcome"] = "pass" if caught else "fail"
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"LLVM #124387: {report['outcome']}. Report: {out / 'report.json'}")
    return 0 if caught else 1


if __name__ == "__main__":
    raise SystemExit(main())

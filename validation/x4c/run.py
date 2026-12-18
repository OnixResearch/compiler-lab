#!/usr/bin/env python3
"""Run the pinned x4c shift cohort with one model mutant.

The lane is opt-in. It reports unavailable when the pinned tree or tool is absent.
"""

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
PIN = "89b725ca3d534089675ef59f1606882218b6a3c8"
TREE = ROOT / ".tools/x4c/src"
TOOL = ROOT / ".tools/x4c/bin/x4c"
PORTS = [1, 2]
WIDTH = 128
COVERAGE = {
    "drop": ["hub::drop_precedes_broadcast", "hub::drop_precedes_unicast",
             "mcast::drop_precedes_nonempty_bitmap"],
    "multicast": ["mcast::bitmap_all_ports", "mcast::bitmap_no_self_replication",
                  "mcast::bitmap_ports_beyond_radix_ignored",
                  "mcast::empty_bitmap_falls_back_to_broadcast"],
    "table_add": ["double_instantiation::instance_tables_hold_separate_entries"],
    "table_clear": ["table_clear::clear_table_entries"],
    "table_miss": ["mcast::no_table_match_yields_no_egress"],
    "shifts": ["shift::counts::wide_variable_counts", "shift::counts::narrow_variable_counts"],
    "slices": ["slice_read::slice_read_across_bytes",
               "slice_assign_empty::cross_byte_egress_port"],
    "endianness": ["headers::ipv6_header_read_write", "vlan::test_vlan_parse"],
}


def unavailable(reason):
    receipt = {"outcome": "unavailable", "detail": reason}
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def head():
    run = subprocess.run(
        ["git", "-C", str(TREE), "rev-parse", "HEAD"],
        capture_output=True, text=True, check=False,
    )
    return run.stdout.strip()


def run_tests(tree, filter_expression):
    started = time.monotonic()
    run = subprocess.run(
        ["cargo", "test", "--release", "-p", "tests", filter_expression],
        cwd=tree, capture_output=True, text=True, timeout=1800,
    )
    return {
        "command": ["cargo", "test", "--release", "-p", "tests", filter_expression],
        "exit_code": run.returncode,
        "wall_s": round(time.monotonic() - started, 2),
        "tail": (run.stderr + run.stdout).strip().splitlines()[-3:],
    }


def main():
    if not TREE.is_dir():
        return unavailable("The pinned x4c tree is absent")
    if not TOOL.is_file():
        return unavailable("The x4c binary is absent")
    actual = head()
    if actual != PIN:
        return unavailable(f"The pinned commit changed: {actual}")
    digest = hashlib.sha256(TOOL.read_bytes()).hexdigest()
    expected = [[port, 1 << port, 1] for port in PORTS]
    sidecar = TREE / "target/debug/libsidecar_lite.dylib"
    prebuild = {"outcome": "present"}
    if not sidecar.is_file():
        started = time.monotonic()
        build = subprocess.run(
            ["cargo", "build"], cwd=TREE, capture_output=True, text=True, timeout=1800
        )
        prebuild = {
            "outcome": "pass" if build.returncode == 0 else "failed",
            "wall_s": round(time.monotonic() - started, 2),
        }
    cohort = run_tests(TREE, "shift")
    full = run_tests(TREE, "")
    full_passed = full["exit_code"] == 0 and "test result: ok" in "\n".join(full["tail"])
    listed = subprocess.run(
        ["cargo", "test", "--release", "-p", "tests", "--", "--list"],
        cwd=TREE, capture_output=True, text=True, timeout=1800,
    )
    names = {line[:-len(": test")] for line in listed.stdout.splitlines() if line.endswith(": test")}
    coverage = {
        category: {"tests": tests, "present": all(name in names for name in tests)}
        for category, tests in COVERAGE.items()
    }
    coverage_ok = all(entry["present"] for entry in coverage.values())
    passed = cohort["exit_code"] == 0 and "test result: ok" in "\n".join(cohort["tail"])
    mutated = {"outcome": "not_run"}
    with tempfile.TemporaryDirectory(prefix="x4c-mutant-") as scratch:
        copy = Path(scratch) / "src"
        shutil.copytree(TREE, copy, symlinks=True, ignore=shutil.ignore_patterns("target"))
        fixture = copy / "test/src/shift.rs"
        text = fixture.read_text()
        changed = text.replace(
            "ports.iter().map(|&port| (port, 1u128 << port, 1)).collect();",
            "ports.iter().map(|&port| (port, 1u128 << (port + 1), 1)).collect();",
        )
        if changed == text:
            mutated = {"outcome": "fixture_changed"}
        else:
            fixture.write_text(changed)
            control = run_tests(copy, "shift::shift_by_egress_port")
            rejected = control["exit_code"] != 0
            mutated = {
                "outcome": "rejected" if rejected else "accepted",
                "detail": "The wrong shift model must fail the pipeline comparison.",
                "run": control,
            }
    front = {"outcome": "not_run"}
    good = TREE / "p4/examples/expressions.p4"
    bad = TREE / "p4/examples/bad/lexer/constants.p4"
    if good.is_file() and bad.is_file():
        accepted = subprocess.run(
            [str(TOOL), "--check", str(good)], capture_output=True, text=True
        )
        rejected = subprocess.run(
            [str(TOOL), "--check", str(bad)], capture_output=True, text=True
        )
        front = {
            "outcome": "pass" if accepted.returncode == 0 and rejected.returncode != 0 else "failed",
            "accepted": {"exit_code": accepted.returncode, "input": "p4/examples/expressions.p4"},
            "rejected": {
                "exit_code": rejected.returncode,
                "input": "p4/examples/bad/lexer/constants.p4",
                "tail": rejected.stderr.strip().splitlines()[-2:],
            },
        }
    harness_dir = LANE / "harness"
    harness = {"outcome": "not_run"}
    if (harness_dir / "Cargo.toml").is_file():
        build = subprocess.run(
            ["cargo", "build", "--release", "--quiet"], cwd=harness_dir,
            capture_output=True, text=True, timeout=1800,
        )
        cases = {}
        for name in ("accepted", "truncated", "table_miss", "table_removed"):
            run = subprocess.run(
                ["cargo", "run", "--release", "--quiet", "--", name],
                cwd=harness_dir, capture_output=True, text=True, timeout=600,
            )
            first = "none"
            for line in run.stdout.splitlines():
                if line.startswith('{"case"'):
                    first = json.loads(line)["first"]
            cases[name] = {
                "exit_code": run.returncode,
                "first": first,
                "stderr_tail": run.stderr.strip().splitlines()[-2:],
            }
        expected_cases = {"accepted": "8:4", "table_miss": "8:0", "table_removed": "8:0"}
        matched = all(cases[name]["first"] == value and cases[name]["exit_code"] == 0
                      for name, value in expected_cases.items())
        finding = None
        if cases["truncated"]["exit_code"] != 0:
            finding = {
                "case": "truncated",
                "expected": "drop",
                "observed": "panic",
                "exit_code": cases["truncated"]["exit_code"],
                "detail": cases["truncated"]["stderr_tail"],
            }
        harness = {
            "outcome": "pass" if matched and build.returncode == 0 else "failed",
            "build_exit_code": build.returncode,
            "cases": cases,
            "finding": finding,
        }
    output_mutant = {"outcome": "not_run"}
    if harness["outcome"] == "pass":
        import shutil as _shutil
        with tempfile.TemporaryDirectory(prefix="x4c-output-") as scratch:
            copy = Path(scratch) / "harness"
            _shutil.copytree(harness_dir, copy, symlinks=True,
                             ignore=_shutil.ignore_patterns("target"))
            manifest = copy / "Cargo.toml"
            absolute = str(TREE / "lang")
            manifest.write_text(
                manifest.read_text().replace("../../../.tools/x4c/src/lang", absolute)
            )
            fixture = copy / "src/add.p4"
            text = fixture.read_text()
            changed = text.replace("hdr.h.c = hdr.h.a + hdr.h.b;",
                                   "hdr.h.c = hdr.h.a ^ hdr.h.b;")
            if changed == text:
                output_mutant = {"outcome": "fixture_changed"}
            else:
                fixture.write_text(changed)
                run = subprocess.run(
                    ["cargo", "run", "--release", "--quiet", "--", "accepted"],
                    cwd=copy, capture_output=True, text=True, timeout=1800,
                )
                first = "none"
                for line in run.stdout.splitlines():
                    if line.startswith('{"case"'):
                        first = json.loads(line)["first"]
                rejected = run.returncode == 0 and first != expected_cases["accepted"]
                output_mutant = {
                    "outcome": "rejected" if rejected else "accepted",
                    "detail": "The xor model must differ from the sum for the (1, 3) input.",
                    "first": first,
                    "expected": expected_cases["accepted"],
                }
    ok = (passed and mutated["outcome"] == "rejected"
          and front["outcome"] == "pass" and full_passed
          and coverage_ok and harness["outcome"] == "pass"
          and output_mutant["outcome"] == "rejected"
          and prebuild["outcome"] != "failed")
    receipt = {
        "outcome": "pass" if ok else "failed",
        "pin": {"commit": actual, "tool_sha256": digest, "ports": PORTS, "width": WIDTH},
        "oracle": {
            "source": "Hand-derived from the shift.p4 bitmap table and the eager egress shift.",
            "expected": expected,
        },
        "prebuild": prebuild,
        "cohort": cohort,
        "full_suite": full,
        "coverage": coverage,
        "harness": harness,
        "output_mutant": output_mutant,
        "mutant": mutated,
        "front_end": front,
        "limit": "The cohort exercises the pinned upstream tests. Passing does not imply full P4, P4 Runtime, or hardware forwarding.",
    }
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "mutant": mutated["outcome"]}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

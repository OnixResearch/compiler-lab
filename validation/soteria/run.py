#!/usr/bin/env python3
"""Run the pinned Soteria law suite on the iddqd harness.

The lane is opt-in. It reports unavailable when a pinned tool is absent.
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent
IDDQD = ROOT / ".tools/iddqd"
PIN = "a794b0a57d18ca3ef5cc261cfbcb6b970301acb4"
SOTERIA_HOME = Path.home() / ".soteria"
CLANG = Path("/nix/store/qsl14qgcaf1y526f6an28kp1s8pal3h1-clang-21.1.8/bin/clang")
LLVM_LIB = Path("/nix/store/a4diviv95h6165dydslhz01mi5wyg4am-llvm-21.1.8-lib/lib")
EXPECTED_PROOFS = 12
LIBRARY_PROOF = "item_set_insert_assigns_dense_indexes"
PARAMS = IDDQD / "crates/iddqd/tests/soteria/params.rs"
HARNESS_DIR = IDDQD / "crates/iddqd/tests/soteria"
HARNESS_FILES = (
    "id_ord_map.rs",
    "id_hash_map.rs",
    "bi_hash_map.rs",
    "tri_hash_map.rs",
    "params.rs",
    "hasher.rs",
    "main.rs",
)
EXPECTED_HARNESS_SHA256 = (
    "31c0c8a5231dedcc27288d04c36754959a00ac10c648e50793802ca62849b85a"
)
REQUIRED_BOUNDS = (
    "pub(crate) const SEQ_OPS: usize = 3;",
    "pub(crate) const TRI_SEQ_OPS: usize = 2;",
    "pub(crate) const SEQ_KEYS: u8 = 2;",
)
EXPECTED_LAWS = [
    f"soteria::{map_name}::{law}"
    for map_name in ("id_ord_map", "id_hash_map", "bi_hash_map", "tri_hash_map")
    for law in (
        "lawful_roundtrip",
        "lawless_operation_sequence",
        "overwrite_fail_fast_is_sound",
    )
]
UNSUPPORTED_MARKERS = ("unsupported", "not supported")
SKIP_MARKERS = ("skipped", "ignored test", "ignoring test")
EXHAUSTED_MARKERS = (
    "out of memory",
    "exhausted",
    "resource limit",
    "stack overflow",
    "sigkill",
)


def lines_with(output, markers):
    return [
        line.strip()
        for line in output.splitlines()
        if any(marker in line.lower() for marker in markers)
    ]


def output_coverage(output, required):
    return {
        "unsupported": lines_with(output, UNSUPPORTED_MARKERS),
        "skipped": lines_with(output, SKIP_MARKERS),
        "exhausted": lines_with(output, EXHAUSTED_MARKERS),
        "missing": [name for name in required if name not in output],
    }


def missing_bounds(text):
    return [line for line in REQUIRED_BOUNDS if line not in text]


def harness_digest(contents):
    digest = hashlib.sha256()
    for name in sorted(contents):
        digest.update(name.encode())
        digest.update(b"\0")
        digest.update(contents[name])
        digest.update(b"\0")
    return digest.hexdigest()


def configuration_changed(reason, details):
    receipt = {"outcome": "configuration_changed", "detail": reason, **details}
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"]}))
    return 1


def run_outcome(exit_code, proofs, expected_proofs, coverage):
    if coverage["unsupported"]:
        return "unsupported"
    if coverage["exhausted"]:
        return "exhausted"
    if exit_code != 0:
        return "failed"
    if (
        coverage["skipped"]
        or coverage["missing"]
        or proofs < expected_proofs
    ):
        return "partial"
    return "pass"


def unavailable(reason):
    receipt = {"outcome": "unavailable", "detail": reason}
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))
    return 1


def head():
    run = subprocess.run(
        ["git", "-C", str(IDDQD), "rev-parse", "HEAD"],
        capture_output=True, text=True, check=False,
    )
    return run.stdout.strip()


def soteria_bin():
    candidates = sorted(SOTERIA_HOME.glob("*/bin/soteria-rust"), reverse=True)
    return candidates[0] if candidates else None


def concrete_baseline():
    command = ["cargo", "test", "-p", "iddqd", "--lib", "--offline", "--no-fail-fast"]
    subprocess.run(
        ["cargo", "clean", "-p", "iddqd"], cwd=IDDQD, capture_output=True, check=False
    )
    cold_started = time.monotonic()
    cold = subprocess.run(
        command, cwd=IDDQD, capture_output=True, text=True, check=False
    )
    cold_wall = time.monotonic() - cold_started
    warm_started = time.monotonic()
    warm = subprocess.run(
        command, cwd=IDDQD, capture_output=True, text=True, check=False
    )
    warm_wall = time.monotonic() - warm_started
    cold_output = cold.stdout + cold.stderr
    test_names = re.findall(r"^test (\S+) \.\.\. ok$", cold_output, re.MULTILINE)
    passed = sum(int(n) for n in re.findall(r"test result: ok\. (\d+) passed", cold_output))
    failed = sum(
        int(n)
        for n in re.findall(r"test result: (?:ok|FAILED)\. \d+ passed; (\d+) failed", cold_output)
    )
    outcome = "pass" if cold.returncode == 0 and warm.returncode == 0 and failed == 0 else "failed"
    return {
        "command": command,
        "outcome": outcome,
        "cold_wall_s": round(cold_wall, 2),
        "wall_s": round(warm_wall, 2),
        "tests": passed,
        "test_names": test_names,
        "failed": failed,
        "same_case": False,
        "detail": "The concrete library tests are separate from the bounded symbolic harness.",
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--timeout-s", type=int, default=3600)
    options = parser.parse_args()
    if not IDDQD.is_dir():
        return unavailable("The pinned iddqd tree is absent")
    actual = head()
    if actual != PIN:
        return unavailable(f"The pinned iddqd commit changed: {actual}")
    binary = soteria_bin()
    if binary is None:
        return unavailable("The Soteria install is absent")
    if not CLANG.is_file() or not LLVM_LIB.is_dir():
        return unavailable("The pinned clang and LLVM library are absent")
    binary_sha256 = hashlib.sha256(binary.read_bytes()).hexdigest()
    pin = {"iddqd": actual, "clang": str(CLANG), "llvm_lib": str(LLVM_LIB)}
    soteria = {
        "home": str(SOTERIA_HOME),
        "binary": str(binary),
        "binary_sha256": binary_sha256,
    }
    if not PARAMS.is_file():
        return unavailable("The pinned Soteria bounds are absent")
    params_text = PARAMS.read_text()
    missing = missing_bounds(params_text)
    bounds = {
        "path": str(PARAMS),
        "sha256": hashlib.sha256(params_text.encode()).hexdigest(),
        "required": list(REQUIRED_BOUNDS),
        "missing": missing,
    }
    if missing:
        return configuration_changed(
            "The pinned Soteria bounds changed.",
            {"pin": pin, "soteria": soteria, "bounds": bounds},
        )
    missing_harness = [
        name for name in HARNESS_FILES if not (HARNESS_DIR / name).is_file()
    ]
    if missing_harness:
        return configuration_changed(
            "The pinned Soteria harness is absent.",
            {
                "pin": pin,
                "soteria": soteria,
                "harness": {
                    "files": list(HARNESS_FILES),
                    "missing": missing_harness,
                },
            },
        )
    contents = {
        name: (HARNESS_DIR / name).read_bytes() for name in HARNESS_FILES
    }
    digest = harness_digest(contents)
    harness = {
        "files": list(HARNESS_FILES),
        "sha256": digest,
        "expected_sha256": EXPECTED_HARNESS_SHA256,
        "matches": digest == EXPECTED_HARNESS_SHA256,
    }
    if not harness["matches"]:
        return configuration_changed(
            "The pinned Soteria harness changed.",
            {"pin": pin, "soteria": soteria, "harness": harness},
        )
    with tempfile.TemporaryDirectory(prefix="soteria-cc-") as scratch:
        wrapper = Path(scratch) / "cc"
        wrapper.write_text(
            "#!/bin/sh\n"
            f"exec env -u DYLD_FALLBACK_LIBRARY_PATH DYLD_LIBRARY_PATH={LLVM_LIB} "
            f"{CLANG} \"$@\"\n"
        )
        wrapper.chmod(0o755)
        environment = dict(os.environ)
        environment["PATH"] = f"{scratch}:{environment['PATH']}"
        environment["SOTERIA_HOME"] = str(SOTERIA_HOME)
        runs = {}
        for name, arguments, required, expected in (
            ("library_proof", ["exec", "crates/iddqd", "--no-color", "--ignore-leaks",
                               "--filter", "::item_set_insert_assigns_dense_indexes$"],
             [LIBRARY_PROOF], 1),
            ("law_suite", ["exec", "crates/iddqd", "--test", "soteria",
                           "--no-color", "--ignore-leaks"],
             EXPECTED_LAWS, EXPECTED_PROOFS),
        ):
            import shutil as _shutil
            _shutil.rmtree(IDDQD / "target/soteria", ignore_errors=True)
            started = time.monotonic()
            try:
                run = subprocess.run(
                    ["bash", "scripts/soteria-rust", *arguments], cwd=IDDQD,
                    capture_output=True, text=True, timeout=options.timeout_s,
                    env=environment,
                )
            except subprocess.TimeoutExpired:
                runs[name] = {
                    "command": ["scripts/soteria-rust", *arguments],
                    "outcome": "timeout",
                    "timeout_s": options.timeout_s,
                }
                (LANE / "receipt.json").write_text(json.dumps({
                    "outcome": "timeout",
                    "runs": runs,
                    "detail": f"The run exceeded {options.timeout_s} seconds.",
                }, indent=2) + "\n")
                print(json.dumps({"outcome": "timeout"}))
                return 1
            output = run.stdout + run.stderr
            proofs = len(re.findall(r"done in [0-9.]+ ?m?s, ran [0-9]+ branch(?:es)?", output))
            coverage = output_coverage(output, required)
            runs[name] = {
                "command": ["scripts/soteria-rust", *arguments],
                "exit_code": run.returncode,
                "wall_s": round(time.monotonic() - started, 2),
                "proofs": proofs,
                "outcome": run_outcome(run.returncode, proofs, expected, coverage),
                "coverage": coverage,
                "sequential_atomics": "An atomic intrinsic was encountered" in output,
                "tail": output.strip().splitlines()[-3:],
            }
    law = runs["law_suite"]
    negative = {"outcome": "not_run"}
    with tempfile.TemporaryDirectory(prefix="soteria-negative-") as scratch:
        import shutil as _shutil
        copy = Path(scratch) / "iddqd"
        _shutil.copytree(IDDQD, copy, symlinks=True,
                         ignore=_shutil.ignore_patterns("target"))
        fixture = copy / "crates/iddqd/tests/soteria/id_hash_map.rs"
        text = fixture.read_text()
        changed = text.replace(
            "map.get(&1u8).map(|i| i.value) == Some(10),",
            "map.get(&1u8).map(|i| i.value) == Some(11),",
            1,
        )
        if changed == text:
            negative = {"outcome": "fixture_changed"}
        else:
            fixture.write_text(changed)
            wrapper = Path(scratch) / "cc"
            wrapper.write_text(
                "#!/bin/sh\n"
                f"exec env -u DYLD_FALLBACK_LIBRARY_PATH DYLD_LIBRARY_PATH={LLVM_LIB} "
                f"{CLANG} \"$@\"\n"
            )
            wrapper.chmod(0o755)
            environment = dict(os.environ)
            environment["PATH"] = f"{scratch}:{environment['PATH']}"
            environment["SOTERIA_HOME"] = str(SOTERIA_HOME)
            run = subprocess.run(
                ["bash", "scripts/soteria-rust", "exec", "crates/iddqd",
                 "--test", "soteria", "--no-color", "--ignore-leaks",
                 "--filter", "lawful_roundtrip"],
                cwd=copy, capture_output=True, text=True,
                timeout=options.timeout_s, env=environment,
            )
            output = run.stdout + run.stderr
            rejected = run.returncode != 0 and "Failed assertion" in output
            negative_coverage = output_coverage(output, [])
            if negative_coverage["unsupported"]:
                negative_outcome = "unsupported"
            elif negative_coverage["exhausted"]:
                negative_outcome = "exhausted"
            elif rejected:
                negative_outcome = "rejected"
            elif negative_coverage["skipped"]:
                negative_outcome = "partial"
            else:
                negative_outcome = "accepted"
            negative = {
                "outcome": negative_outcome,
                "coverage": negative_coverage,
                "detail": "A changed expected value must fail the assertion.",
                "exit_code": run.returncode,
                "tail": output.strip().splitlines()[-3:],
                "replay_command": ["scripts/soteria-rust", "exec", "crates/iddqd",
                                   "--test", "soteria", "--filter", "lawful_roundtrip"],
                "replay_note": "The failing law is one deterministic branch, so the same command replays it without a model or generator call.",
            }
    outcomes = [runs[name]["outcome"] for name in ("library_proof", "law_suite")]
    if all(outcome == "pass" for outcome in outcomes) and negative["outcome"] == "rejected":
        overall = "pass"
    elif any(outcome == "unsupported" for outcome in outcomes) or negative["outcome"] == "unsupported":
        overall = "unsupported"
    elif any(outcome == "exhausted" for outcome in outcomes) or negative["outcome"] == "exhausted":
        overall = "exhausted"
    elif any(outcome == "failed" for outcome in outcomes) or negative["outcome"] == "accepted":
        overall = "failed"
    elif any(outcome == "partial" for outcome in outcomes) or negative["outcome"] == "partial":
        overall = "partial"
    else:
        overall = "failed"
    concrete = concrete_baseline()
    ok = overall == "pass" and concrete["outcome"] == "pass"
    receipt = {
        "outcome": overall,
        "pin": pin,
        "soteria": soteria,
        "bounds": bounds,
        "harness": harness,
        "runs": runs,
        "negative_control": negative,
        "concrete_baseline": concrete,
        "coverage": {
            "expected_proofs": {"library_proof": 1, "law_suite": EXPECTED_PROOFS},
            "observed_proofs": {
                "library_proof": runs["library_proof"]["proofs"],
                "law_suite": law["proofs"],
            },
            "required_laws": EXPECTED_LAWS,
            "missing_laws": law["coverage"]["missing"],
            "missing_library_proof": runs["library_proof"]["coverage"]["missing"],
        },
        "decision": {
            "status": "retain-current",
            "reason": "The bounded symbolic laws stay opt-in. The concrete Miri lane does not execute this symbolic harness.",
            "measured": {
                "library_proof_wall_s": runs["library_proof"]["wall_s"],
                "law_suite_wall_s": law["wall_s"],
                "total_wall_s": round(
                    runs["library_proof"]["wall_s"] + law["wall_s"], 2
                ),
                "concrete_lib_wall_s": concrete["cold_wall_s"],
                "total_with_concrete_wall_s": round(
                    runs["library_proof"]["wall_s"]
                    + law["wall_s"]
                    + concrete["cold_wall_s"],
                    2,
                ),
            },
            "unmeasured": [
                "A same-case Miri or ASan comparison is unavailable because the laws use symbolic nondeterminism.",
            ],
            "scope": "Bounded symbolic law checks only. No universal collection proof.",
        },
        "trust": {
            "checked": [
                "The Soteria Rust symbolic executor and its Z3 solver",
                "charon and obol for the ULLBC build",
                "The pinned iddqd harness at the recorded commit",
            ],
            "disclosures": [
                "Each law exercises one leaf configuration.",
                "The Ord arm uses a lawful Hash.",
                "Drop and leak behaviour are omitted.",
                "Overwrite unwind coverage is limited to the exercised cases.",
                "Atomic intrinsics run as sequential code.",
            ],
            "limit": "Atomic intrinsics run as sequential code, so concurrent behaviour is not modeled. The laws are bounded symbolic checks, not a universal collection proof.",
        },
    }
    (LANE / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "proofs": law["proofs"]}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

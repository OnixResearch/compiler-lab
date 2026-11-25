#!/usr/bin/env python3
"""Run the pinned Soteria law suite on the iddqd harness.

The lane is opt-in. It reports unavailable when a pinned tool is absent.
"""

import argparse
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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--timeout-s", type=int, default=3600)
    options = parser.parse_args()
    if not IDDQD.is_dir():
        return unavailable("The pinned iddqd tree is absent")
    actual = head()
    if actual != PIN:
        return unavailable(f"The pinned iddqd commit changed: {actual}")
    if soteria_bin() is None:
        return unavailable("The Soteria install is absent")
    if not CLANG.is_file() or not LLVM_LIB.is_dir():
        return unavailable("The pinned clang and LLVM library are absent")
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
        for name, arguments in (
            ("library_proof", ["exec", "crates/iddqd", "--no-color", "--ignore-leaks",
                               "--filter", "::item_set_insert_assigns_dense_indexes$"]),
            ("law_suite", ["exec", "crates/iddqd", "--test", "soteria",
                           "--no-color", "--ignore-leaks"]),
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
            runs[name] = {
                "command": ["scripts/soteria-rust", *arguments],
                "exit_code": run.returncode,
                "wall_s": round(time.monotonic() - started, 2),
                "proofs": proofs,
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
            negative = {
                "outcome": "rejected" if rejected else "accepted",
                "detail": "A changed expected value must fail the assertion.",
                "exit_code": run.returncode,
                "tail": output.strip().splitlines()[-3:],
                "replay_command": ["scripts/soteria-rust", "exec", "crates/iddqd",
                                   "--test", "soteria", "--filter", "lawful_roundtrip"],
                "replay_note": "The failing law is one deterministic branch, so the same command replays it without a model or generator call.",
            }
    ok = (runs["library_proof"]["exit_code"] == 0
          and law["exit_code"] == 0
          and law["proofs"] == EXPECTED_PROOFS
          and "error" not in "\n".join(law["tail"])
          and negative["outcome"] == "rejected")
    receipt = {
        "outcome": "pass" if ok else "failed",
        "pin": {"iddqd": actual, "clang": str(CLANG), "llvm_lib": str(LLVM_LIB)},
        "soteria": {"home": str(SOTERIA_HOME), "binary": str(soteria_bin())},
        "runs": runs,
        "negative_control": negative,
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

#!/usr/bin/env python3
"""Replay retained Lean exports through the fresh kernel checks.

The lane keeps the export closure from a corpus run, hashes it, and runs the
official export and Nanoda again. A warm result is admitted only with both
fresh checker verdicts. The elapsed times are recorded per leg.
"""

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
CORPUS = ["application-saturating-counter-positive", "application-slice-range-positive"]
SOURCES = {
    "application-saturating-counter-positive": ("applicationSaturating", ["satAdd_capped"]),
    "application-slice-range-positive": ("applicationSlice",
                                         ["boundedEnd_fits", "boundedEnd_wraps", "boundedEnd_over"]),
}


def timed(command, env, timeout=600, cwd=None):
    start = time.monotonic()
    done = subprocess.run(command, capture_output=True, text=True, env=env, timeout=timeout, cwd=cwd)
    return {"exit": done.returncode, "seconds": round(time.monotonic() - start, 3),
            "stdout": done.stdout[-400:], "stderr": done.stderr[-400:]}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--profiles", type=Path, default=ROOT / ".tools/lean-recheck/profiles.json")
    parser.add_argument("--toolchain", default="leanprover/lean4:v4.35.0")
    parser.add_argument("--corpus-root", type=Path,
                        default=Path(tempfile.gettempdir()) / "lean-corpus")
    parser.add_argument("--out", type=Path, default=ROOT / "validation/lean_reuse/receipt.json")
    parser.add_argument("--expect", type=Path)
    parser.add_argument("--corpus-root-override", type=Path)
    args = parser.parse_args()

    if args.corpus_root_override is not None:
        args.corpus_root = args.corpus_root_override
    profiles = json.loads(args.profiles.read_text())
    profile = profiles["profiles"][args.toolchain]
    sysroot = str(Path(profile["replay_lean"]["path"]).parent.parent)
    env = {"PATH": "/usr/bin:/bin", "LEAN_SYSROOT": sysroot, "HOME": str(Path.home())}

    expected = {}
    if args.expect is not None:
        previous = json.loads(args.expect.read_text())
        expected = {item["case"]: item["export_sha256"] for item in previous["results"]
                    if "export_sha256" in item}
    lean = profile["lean"]["path"]
    exporter = profile["exporter"]["path"]
    corpus_dir = ROOT / "src/validation/lean_recheck/corpus"

    results = []
    for case in CORPUS:
        export = args.corpus_root / f"{case}-check/kernel-recheck/accepted.ndjson"
        if not export.is_file():
            results.append({"case": case, "outcome": "absent", "path": str(export)})
            continue
        digest = hashlib.sha256(export.read_bytes()).hexdigest()
        if case in expected and expected[case] != digest:
            results.append({"case": case, "export_sha256": digest, "outcome": "stale-export"})
            continue
        official = timed([profile["official_export"]["path"], str(export)], env)
        config = Path(tempfile.mkdtemp()) / "nanoda.json"
        config.write_text(json.dumps({
            "export_file_path": str(export), "use_stdin": False, "num_threads": 1,
            "stack_size_bytes": 268435456,
            "permitted_axioms": ["propext", "Quot.sound", "Classical.choice"],
            "unpermitted_axiom_hard_error": True, "unsafe_permit_all_axioms": False,
            "nat_extension": True, "string_extension": True,
            "print_success_message": True, "pp_to_stdout": True,
        }))
        nanoda = timed([profile["nanoda"]["path"], str(config)], env)
        cold = None
        if case in SOURCES:
            module, declarations = SOURCES[case]
            work = Path(tempfile.mkdtemp())
            (work / f"{module}.lean").write_bytes((corpus_dir / f"{module}.lean").read_bytes())
            compile_leg = timed([lean, "-o", f"{module}.olean", f"{module}.lean"], env,
                                timeout=1800, cwd=work)
            cold_env = dict(env)
            cold_env["LEAN_PATH"] = str(work)
            export_leg = timed([exporter, module, "--", *declarations], cold_env,
                               timeout=1800, cwd=work)
            cold = {"compile": compile_leg, "export": export_leg,
                    "seconds": round(compile_leg["seconds"] + export_leg["seconds"], 3)}
        accepted = ("COMPILER_LAB_KERNEL_ACCEPTED" in official["stdout"]
                    or official["exit"] == 0) and nanoda["exit"] == 0
        results.append({
            "case": case,
            "export_sha256": digest,
            "official": official,
            "nanoda": nanoda,
            "cold": cold,
            "outcome": "accepted" if accepted else "rejected-or-error",
        })

    receipt = {
        "schema": 1,
        "issue": 175,
        "profile": {"toolchain": args.toolchain,
                    "official_export": profile["official_export"]["sha256"],
                    "nanoda": profile["nanoda"]["sha256"],
                    "exporter": profile["exporter"]["sha256"]},
        "results": results,
        "outcome": "pass" if all(item["outcome"] == "accepted" for item in results) else "non_success",
        "limit": ("The warm leg reuses a retained export and re-runs both kernel checks. "
                  "The cold leg rebuilds the module and re-exports it for the baseline. "
                  "Selective invalidation is not claimed."),
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"],
                      "cases": {item["case"]: item["outcome"] for item in results}}, indent=2))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

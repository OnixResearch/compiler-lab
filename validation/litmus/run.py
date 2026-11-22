#!/usr/bin/env python3
"""Run bounded Rust atomics litmus tests with native rustc and Miri."""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

FIXTURES = ["message_passing", "store_buffering", "load_buffering", "data_race"]
NATIVE_TRIALS = 2000
MIRI_SEEDS = [0, 1, 2]
MIRI_TOOLCHAIN = "nightly-2026-10-19"
CRANELIFT_TOOLCHAIN = "nightly-2026-10-19"
NIGHTLY_TOOLCHAIN = "nightly-2026-10-19"
HERD7_TESTS = {
    "message_passing": "MP.litmus",
    "store_buffering": "SB.litmus",
    "load_buffering": "LB.litmus",
    "data_race": "DR.litmus",
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(name):
    return shutil.which(name)


def run(command, cwd=None, env=None, timeout=120):
    started = time.perf_counter()
    try:
        result = subprocess.run(
            command, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout
        )
        return {
            "command": " ".join(command),
            "exit_code": result.returncode,
            "stdout": result.stdout,
            "stderr": result.stderr,
            "elapsed_ms": round((time.perf_counter() - started) * 1000, 3),
        }
    except subprocess.TimeoutExpired:
        return {
            "command": " ".join(command),
            "exit_code": None,
            "stdout": "",
            "stderr": "timeout",
            "elapsed_ms": round((time.perf_counter() - started) * 1000, 3),
        }


def native_outcomes(binary, trials):
    counts = Counter()
    failures = 0
    for _ in range(trials):
        result = subprocess.run([binary], capture_output=True, text=True, timeout=30)
        if result.returncode != 0:
            failures += 1
            counts[f"exit:{result.returncode}"] += 1
        else:
            counts[result.stdout.strip()] += 1
    return {"trials": trials, "outcomes": dict(counts), "failures": failures}


def miri_project(out, name, source):
    project = out / "miri" / name
    (project / "src").mkdir(parents=True)
    (project / "Cargo.toml").write_text(
        f'[package]\nname = "litmus_{name}"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    shutil.copyfile(source, project / "src" / "main.rs")
    return project


def miri_runs(out, name, source, sysroot):
    project = miri_project(out, name, source)
    env = os.environ.copy()
    env["MIRI_SYSROOT"] = str(sysroot)
    env["CARGO_TARGET_DIR"] = str(out / "miri-target")
    runs = []
    for seed in MIRI_SEEDS:
        env["MIRIFLAGS"] = f"-Zmiri-seed={seed}"
        result = run(
            ["cargo", f"+{MIRI_TOOLCHAIN}", "miri", "run"],
            cwd=project,
            env=env,
            timeout=120,
        )
        runs.append(
            {
                "seed": seed,
                "exit_code": result["exit_code"],
                "stdout": result["stdout"].strip(),
                "stderr_tail": result["stderr"].strip().splitlines()[-3:],
                "elapsed_ms": result["elapsed_ms"],
            }
        )
    return runs


def herd7_runs(herd7, libdir, tests):
    results = {}
    for name, filename in HERD7_TESTS.items():
        result = run(
            [herd7, "-set-libdir", str(libdir), "-c11", str(tests / filename)],
            timeout=120,
        )
        text = result["stdout"] + result["stderr"]
        observation = re.search(r"Observation\s+(\S+)\s+(\S+)", text)
        results[name] = {
            "file": filename,
            "command": result["command"],
            "exit_code": result["exit_code"],
            "verdict": observation.group(2) if observation else None,
            "flag_undef": "*undef*" in text,
            "stdout_tail": text.strip().splitlines()[-6:],
            "elapsed_ms": result["elapsed_ms"],
        }
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--herd7", type=Path)
    parser.add_argument("--herd7-libdir", type=Path)
    parser.add_argument(
        "--miri-sysroot",
        type=Path,
        default=Path(__file__).resolve().parents[2] / ".tools/miri-sysroot",
    )
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists():
        raise SystemExit(f"The output path already exists at {out}")
    out.mkdir(parents=True)
    fixtures = Path(__file__).resolve().parent / "fixtures"
    rustc = command("rustc")
    cargo = command("cargo")
    if not rustc or not cargo:
        raise SystemExit("rustc and cargo are needed")
    if not args.miri_sysroot.is_dir():
        raise SystemExit(f"The Miri sysroot is absent at {args.miri_sysroot}")
    miri_version = run(
        ["cargo", f"+{MIRI_TOOLCHAIN}", "miri", "--version"],
        env={**os.environ, "MIRI_SYSROOT": str(args.miri_sysroot)},
    )
    native_dir = out / "native"
    native_dir.mkdir()
    records = []
    for name in FIXTURES:
        source = fixtures / f"{name}.rs"
        binary = native_dir / name
        build = run([rustc, "-O", "--edition", "2021", str(source), "-o", str(binary)])
        native = {"build": build, "outcomes": None}
        if build["exit_code"] == 0:
            native["outcomes"] = native_outcomes(binary, NATIVE_TRIALS)
        miri = miri_runs(out, name, source, args.miri_sysroot)
        records.append(
            {
                "name": name,
                "source": source.name,
                "source_sha256": digest(source),
                "native": native,
                "miri": miri,
            }
        )
    cranelift_dir = out / "cranelift"
    cranelift_dir.mkdir()
    nightly_dir = out / "nightly"
    nightly_dir.mkdir()
    for record in records:
        source = fixtures / f"{record['name']}.rs"
        binary = cranelift_dir / record["name"]
        build = run(
            [
                rustc,
                f"+{CRANELIFT_TOOLCHAIN}",
                "-Zcodegen-backend=cranelift",
                "-O",
                "--edition",
                "2021",
                str(source),
                "-o",
                str(binary),
            ]
        )
        record["cranelift"] = {"build": build, "outcomes": None}
        if build["exit_code"] == 0:
            record["cranelift"]["outcomes"] = native_outcomes(binary, NATIVE_TRIALS)
        nightly_binary = nightly_dir / record["name"]
        nightly_build = run(
            [
                rustc,
                f"+{NIGHTLY_TOOLCHAIN}",
                "-O",
                "--edition",
                "2021",
                str(source),
                "-o",
                str(nightly_binary),
            ]
        )
        record["nightly_llvm"] = {"build": nightly_build, "outcomes": None}
        if nightly_build["exit_code"] == 0:
            record["nightly_llvm"]["outcomes"] = native_outcomes(
                nightly_binary, NATIVE_TRIALS
            )
    herd7_path = str(args.herd7) if args.herd7 else command("herd7")
    herd7_libdir = args.herd7_libdir
    if herd7_path and herd7_libdir is None:
        candidate = Path(herd7_path).resolve().parents[1] / "share/herdtools7/herd"
        if candidate.is_dir():
            herd7_libdir = candidate
    herd7_version = None
    herd7_records = {}
    if herd7_path:
        herd7_version = run([herd7_path, "-version"])["stdout"].strip()
        if herd7_libdir is not None and Path(herd7_libdir).is_dir():
            herd7_records = herd7_runs(
                herd7_path,
                herd7_libdir,
                Path(__file__).resolve().parent / "herd7",
            )
    genmc = command("genmc")
    cranelift_version = run([rustc, f"+{CRANELIFT_TOOLCHAIN}", "--version"])["stdout"].strip()
    nightly_version = run([rustc, f"+{NIGHTLY_TOOLCHAIN}", "--version"])["stdout"].strip()
    race = next(record for record in records if record["name"] == "data_race")
    store_buffering = next(record for record in records if record["name"] == "store_buffering")
    race_miri_failed = all(run["exit_code"] not in (0, None) for run in race["miri"])
    race_native_ok = (
        race["native"]["outcomes"] is not None and race["native"]["outcomes"]["failures"] == 0
    )
    race_cranelift_ok = (
        race["cranelift"]["outcomes"] is not None
        and race["cranelift"]["outcomes"]["failures"] == 0
    )
    race_nightly_ok = (
        race["nightly_llvm"]["outcomes"] is not None
        and race["nightly_llvm"]["outcomes"]["failures"] == 0
    )
    cranelift_11 = (store_buffering["cranelift"]["outcomes"] or {}).get("outcomes", {}).get("11", 0)
    nightly_11 = (store_buffering["nightly_llvm"]["outcomes"] or {}).get("outcomes", {}).get("11", 0)
    race_herd7_flagged = herd7_records.get("data_race", {}).get("flag_undef", False)
    receipt = {
        "schema": 1,
        "issue": 263,
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "tools": {
            "rustc": run([rustc, "--version"])["stdout"].strip(),
            "cargo": run([cargo, "--version"])["stdout"].strip(),
            "miri": miri_version["stdout"].strip(),
            "miri_toolchain": MIRI_TOOLCHAIN,
            "miri_sysroot": str(args.miri_sysroot),
            "herd7": herd7_path,
            "herd7_version": herd7_version,
            "herd7_libdir": str(herd7_libdir) if herd7_libdir else None,
            "genmc": genmc,
            "cranelift": f"rustc +{CRANELIFT_TOOLCHAIN} -Zcodegen-backend=cranelift",
            "cranelift_version": cranelift_version,
            "nightly_llvm_version": nightly_version,
        },
        "fixtures": records,
        "anomalies": {
            "store_buffering_11": {
                "cranelift": cranelift_11,
                "nightly_llvm": nightly_11,
                "reported": cranelift_11 > 0 and nightly_11 == 0,
            }
        },
        "herd7": {
            "fixtures": herd7_records,
            "data_race_flagged": race_herd7_flagged,
        },
        "controls": {
            "data_race_native_completed": race_native_ok,
            "data_race_cranelift_completed": race_cranelift_ok,
            "data_race_nightly_llvm_completed": race_nightly_ok,
            "data_race_miri_failed": race_miri_failed,
            "data_race_herd7_flagged": race_herd7_flagged,
        },
        "outcome": "partial",
        "limitations": [
            "Miri interprets MIR and does not execute compiled atomics.",
            "Herd7 checks a C11 transcription, not the compiled Rust atomics.",
            "Native, Cranelift, and nightly LLVM runs sample one host.",
            "GenMC is absent, so the model-checker comparison is incomplete.",
            "The store-buffering 11 outcome is a finding for review, not a confirmed compiler bug.",
            "The litmus outcomes are observations, not a weak-memory proof.",
            "The default lanes stay unchanged.",
        ],
    }
    (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    for record in records:
        native = record["native"]["outcomes"]
        cranelift = record["cranelift"]["outcomes"]
        nightly = record["nightly_llvm"]["outcomes"]
        print(
            f"{record['name']}: native={native} cranelift={cranelift} "
            f"nightly={nightly} miri={[r['exit_code'] for r in record['miri']]}"
        )
    print(f"herd7: {[(name, record['verdict']) for name, record in herd7_records.items()]}")
    print(f"anomalies: {receipt['anomalies']}")
    print(f"controls: {receipt['controls']}")
    print(f"outcome: {receipt['outcome']}")
    return 0 if race_miri_failed and race_cranelift_ok and (not herd7_records or race_herd7_flagged) else 1


if __name__ == "__main__":
    sys.exit(main())

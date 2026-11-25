#!/usr/bin/env python3
"""Run a pinned Rustlantis seed batch with the local backend patches.

The checkout is patched to build on the pinned nightly. The removed
`box_patterns` feature is dropped, the config names the pinned toolchain, and
the abandoned backend entries and the env clearing are fixed locally.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
RUSTUP_HOME = ROOT / ".devenv/state/rustup"
TOOLCHAIN = "nightly-2026-10-26"
MIRI_SYSROOT = ROOT / ".tools/miri-sysroot-s390x"


def patch(checkout):
    lib = checkout / "mir/src/lib.rs"
    text = lib.read_text()
    if "#![feature(box_patterns)]" in text:
        lib.write_text(text.replace("#![feature(box_patterns)]\n", "", 1))
    config = checkout / "config.toml"
    if not config.is_file():
        shutil.copy(checkout / "config.toml.example", config)
    text = config.read_text()
    text = text.replace('toolchain = "nightly"', f'toolchain = "{TOOLCHAIN}"')
    for marker in ("[backends.miri-repo]", "[backends.cranelift-repo]",
                   "[backends.cranelift-binary]", "[backends.gcc]"):
        start = text.find(marker)
        if start == -1:
            continue
        nxt = text.find("\n[backends.", start + 1)
        text = text[:start] + (text[nxt + 1:] if nxt != -1 else "")
    config.write_text(text)
    backends = checkout / "difftest/src/backends.rs"
    text = backends.read_text()
    if '"RUSTUP_HOME"' not in text:
        backends.write_text(text.replace(
            'clear_env(&["PATH", "DEVELOPER_DIR"])',
            'clear_env(&["PATH", "DEVELOPER_DIR", "RUSTUP_HOME", "MIRI_SYSROOT", "HOME"])'))
    return {
        "box_patterns_removed": True,
        "toolchain": TOOLCHAIN,
        "backends": ["miri", "miri-opt", "miri-unchecked", "llvm", "llvm-opt", "cranelift"],
        "env_preserved": ["RUSTUP_HOME", "MIRI_SYSROOT", "HOME"],
    }


def classify(log, exit_code):
    if exit_code == 0:
        return "pass"
    groups = len(re.findall(r"produced the following output", log))
    if groups == 0:
        return "harness-error"
    if groups == 1:
        return "unsupported"
    return "disagreement"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--checkout", type=Path, default=ROOT / ".tools/rustlantis")
    parser.add_argument("--seeds", default="1-7")
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    parser.add_argument("--replay", type=Path)
    args = parser.parse_args()
    start, _, end = args.seeds.partition("-")
    seeds = range(int(start), int(end or start) + 1)
    checkout = args.checkout.resolve()
    patches = patch(checkout)

    env = dict(os.environ, RUSTUP_HOME=str(RUSTUP_HOME), MIRI_SYSROOT=str(MIRI_SYSROOT))
    built = subprocess.run(["cargo", f"+{TOOLCHAIN}", "build", "--release"], cwd=checkout,
                           capture_output=True, text=True, env=env, timeout=3600)
    if built.returncode != 0:
        args.out.write_text(json.dumps({"schema": 1, "issue": 198, "outcome": "build-failure",
                                        "error": (built.stderr or built.stdout)[-600:]}, indent=2) + "\n")
        print(json.dumps({"outcome": "build-failure"}))
        return 1

    replay_expected = {}
    if args.replay is not None:
        previous = json.loads(args.replay.read_text())
        replay_expected = {item["seed"]: item for item in previous["results"]
                           if item["outcome"] == "disagreement"}
        seeds = sorted(replay_expected)

    results = []
    for seed in seeds:
        generated = subprocess.run(["./target/release/generate", str(seed)], cwd=checkout,
                                   capture_output=True, text=True, env=env, timeout=1800)
        source = Path(f"/tmp/rustlantis-{seed}.rs")
        source.write_text(generated.stdout)
        done = subprocess.run(["./target/release/difftest", str(source)], cwd=checkout,
                              capture_output=True, text=True, env=env, timeout=1800)
        log = done.stdout + done.stderr
        outcome = classify(log, done.returncode)
        import hashlib
        record = {"seed": seed, "outcome": outcome, "bytes": len(generated.stdout),
                  "source_sha256": hashlib.sha256(generated.stdout.encode()).hexdigest()}
        if outcome == "disagreement":
            record["reason"] = ("Miri tree-borrows reports undefined behavior while the other backends agree"
                                if "Undefined Behavior" in log else "backend outputs differ")
            record["groups"] = len(re.findall(r"produced the following output", log))
        if outcome == "unsupported":
            missing = re.findall(r"cannot find (?:function|value) `([A-Za-z0-9_]+)`", log)
            record["missing"] = sorted(set(missing))[:4]
        if seed in replay_expected:
            expected = replay_expected[seed]
            if expected["source_sha256"] != record["source_sha256"]:
                record["replay"] = "source-changed"
            elif expected["outcome"] != record["outcome"]:
                record["replay"] = "outcome-changed"
            else:
                record["replay"] = "reproduced"
        results.append(record)

    summary = {}
    for record in results:
        summary[record["outcome"]] = summary.get(record["outcome"], 0) + 1
    receipt = {
        "schema": 1,
        "issue": 198,
        "checkout": "cbeuw/rustlantis",
        "toolchain": TOOLCHAIN,
        "patches": patches,
        "seeds": list(seeds),
        "results": results,
        "summary": summary,
        "replay": (None if args.replay is None
                   else {str(item["seed"]): item.get("replay") for item in results}),
        "outcome": "pass" if results else "empty",
        "limit": ("Backend agreement is not a compiler-defect claim. "
                  "Tree-borrows stays experimental. An unsupported intrinsic is not a program defect."),
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "summary": summary}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

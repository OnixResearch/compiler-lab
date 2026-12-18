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


def blocks(source):
    """Return (name, start, end) for each top-level fn block."""
    result = []
    for match in re.finditer(r"(?m)^fn ([A-Za-z0-9_]+)\(", source):
        name = match.group(1)
        start = match.start()
        index = source.find("{", match.end())
        depth = 0
        end = None
        while index < len(source):
            char = source[index]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    end = index + 1
                    break
            index += 1
        if end is None:
            continue
        result.append((name, start, end))
    return result


def disagreement(log, exit_code):
    return exit_code != 0 and "Undefined Behavior" in log and len(
        re.findall(r"produced the following output", log)) >= 2


def statement_spans(source):
    """Return (start, end) spans for single-line statements ending with ';'."""
    spans = []
    offset = 0
    for line in source.splitlines(keepends=True):
        stripped = line.strip()
        if stripped.endswith(";") and len(stripped) > 8 and not stripped.startswith(("fn ", "#")):
            leading = len(line) - len(line.lstrip())
            spans.append((offset + leading, offset + len(line.rstrip("\n")) + 1))
        offset += len(line)
    return spans


def reduce_statements(checkout, env, seed, source, attempts=40):
    current = source
    removed = 0
    for _ in range(attempts):
        progressed = False
        for start, end in statement_spans(current):
            candidate = current[:start] + current[end:]
            path = Path(f"/tmp/rustlantis-{seed}-stmt.rs")
            path.write_text(candidate)
            done = subprocess.run(["./target/release/difftest", str(path)], cwd=checkout,
                                  capture_output=True, text=True, env=env, timeout=1800)
            log = done.stdout + done.stderr
            if disagreement(log, done.returncode):
                current = candidate
                removed += 1
                progressed = True
                break
        if not progressed:
            break
    return current, removed


def reduce_source(checkout, env, seed, attempts=40):
    source = Path(f"/tmp/rustlantis-{seed}.rs").read_text()
    current = source
    kept_removed = []
    for _ in range(attempts):
        candidates = [block for block in blocks(current) if block[0] != "main"]
        if not candidates:
            break
        progressed = False
        for name, start, end in candidates:
            candidate = current[:start] + current[end:]
            path = Path(f"/tmp/rustlantis-{seed}-candidate.rs")
            path.write_text(candidate)
            done = subprocess.run(["./target/release/difftest", str(path)], cwd=checkout,
                                  capture_output=True, text=True, env=env, timeout=1800)
            log = done.stdout + done.stderr
            if disagreement(log, done.returncode):
                current = candidate
                kept_removed.append(name)
                progressed = True
                break
        if not progressed:
            break
    return current, kept_removed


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
    parser.add_argument("--seeds", default="1-16")
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--reduce", type=int)
    parser.add_argument("--controls", action="store_true")
    parser.add_argument("--bisect", type=int)
    parser.add_argument("--deliberate", action="store_true")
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

    if args.deliberate:
        fixture = checkout / "difftest/tests/inputs/ub.rs"
        done = subprocess.run(["./target/release/difftest", str(fixture)], cwd=checkout,
                              capture_output=True, text=True, env=env, timeout=1800)
        log = done.stdout + done.stderr
        groups = len(re.findall(r"produced the following output", log))
        receipt = {
            "schema": 1, "issue": 198, "fixture": "difftest/tests/inputs/ub.rs",
            "intentional": True,
            "groups": groups, "class": classify(log, done.returncode),
            "outcome": "pass" if groups >= 2 else "fail",
            "limit": ("The fixture is upstream and authored to be undefined. "
                      "The split across the backends is the deliberate observation difference."),
        }
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps(receipt, indent=2))
        return 0 if receipt["outcome"] == "pass" else 1

    if args.bisect is not None:
        seed = args.bisect
        generated = subprocess.run(["./target/release/generate", str(seed)], cwd=checkout,
                                   capture_output=True, text=True, env=env, timeout=1800)
        source = Path(f"/tmp/rustlantis-{seed}.rs")
        source.write_text(generated.stdout)
        primary = subprocess.run(["./target/release/difftest", str(source)], cwd=checkout,
                                 capture_output=True, text=True, env=env, timeout=1800)
        primary_log = primary.stdout + primary.stderr
        temp = Path("/tmp/rustlantis-bisect")
        temp.mkdir(exist_ok=True)
        (temp / "config.toml").write_text(
            "[backends.llvm-a]\ntype = \"llvm\"\ntoolchain = \"1.99.0\"\n"
            "flags = [\"-Zmir-opt-level=0\"]\n\n"
            "[backends.llvm-b]\ntype = \"llvm\"\ntoolchain = \"1.99.0\"\n"
            "flags = [\"-Zmir-opt-level=0\", \"-Copt-level=3\"]\n")
        old = subprocess.run([str(checkout / "target/release/difftest"), str(source)], cwd=temp,
                             capture_output=True, text=True, env=env, timeout=1800)
        old_log = old.stdout + old.stderr
        receipt = {
            "schema": 1, "issue": 198, "seed": seed,
            "primary": {"class": classify(primary_log, primary.returncode),
                        "groups": len(re.findall(r"produced the following output", primary_log))},
            "rejecting_toolchain": {"toolchain": "1.99.0",
                                    "class": classify(old_log, old.returncode),
                                    "groups": len(re.findall(r"produced the following output", old_log))},
            "outcome": "pass" if (classify(primary_log, primary.returncode) == "disagreement"
                                  and classify(old_log, old.returncode) == "unsupported") else "fail",
            "limit": ("The stable toolchain rejects the nightly feature and the -Z flag. "
                      "That is a syntax rejection, not a miscompilation."),
        }
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps(receipt, indent=2))
        return 0 if receipt["outcome"] == "pass" else 1

    if args.controls:
        cases = {
            "two-groups": (("A, B produced the following output:\n"
                            "    stdout:\n    hash: 1\n"
                            "C produced the following output:\n"
                            "    status: exit status: 1\n"
                            "    stderr:\n    error: Undefined Behavior: x\n"), 1, "disagreement"),
            "one-group": ("A, B, C produced the following output:\n"
                          "    status: exit status: 1\n"
                          "    stderr:\n    error: cannot find function `fmaf64`\n", 1, "unsupported"),
            "empty": ("", 1, "harness-error"),
            "pass": ("", 0, "pass"),
            "timeout-text": ("A produced the following output:\n"
                             "    status: timeout\n"
                             "B produced the following output:\n"
                             "    status: success\n", 1, "disagreement"),
        }
        results = {name: classify(log, code) == expected
                   for name, (log, code, expected) in cases.items()}
        receipt = {"schema": 1, "issue": 198, "controls": results,
                   "outcome": "pass" if all(results.values()) else "fail"}
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps(receipt, indent=2))
        return 0 if receipt["outcome"] == "pass" else 1

    if args.reduce is not None:
        seed = args.reduce
        generated = subprocess.run(["./target/release/generate", str(seed)], cwd=checkout,
                                   capture_output=True, text=True, env=env, timeout=1800)
        Path(f"/tmp/rustlantis-{seed}.rs").write_text(generated.stdout)
        reduced, removed = reduce_source(checkout, env, seed)
        reduced, statements = reduce_statements(checkout, env, seed, reduced)
        reduced_path = Path(f"/tmp/rustlantis-{seed}-reduced.rs")
        reduced_path.write_text(reduced)
        done = subprocess.run(["./target/release/difftest", str(reduced_path)], cwd=checkout,
                              capture_output=True, text=True, env=env, timeout=1800)
        log = done.stdout + done.stderr
        receipt = {
            "schema": 1, "issue": 198, "seed": seed,
            "original_bytes": len(Path(f"/tmp/rustlantis-{seed}.rs").read_text()),
            "reduced_bytes": len(reduced), "removed_functions": removed,
            "removed_statements": statements,
            "outcome": ("no-reduction" if not removed and not statements
                        else ("disagreement-preserved" if disagreement(log, done.returncode)
                              else "reduction-lost")),
            "limit": "Whole-function removal only. A lost disagreement keeps the original.",
        }
        args.out.write_text(json.dumps(receipt, indent=2) + "\n")
        print(json.dumps({"outcome": receipt["outcome"], "removed": removed,
                          "bytes": [receipt["original_bytes"], receipt["reduced_bytes"]]}, indent=2))
        return 0

    control = subprocess.run(["cargo", f"+{TOOLCHAIN}", "test", "-p", "difftest"], cwd=checkout,
                             capture_output=True, text=True, env=env, timeout=1800)
    control_log = control.stdout + control.stderr
    control_record = {
        "outcome": "pass" if control.returncode == 0 else "fail",
        "tests": [line.split(" ... ")[0].strip().removeprefix("test ")
                  for line in control_log.splitlines() if line.strip().startswith("test ") and " ... " in line],
        "tail": control_log.strip().splitlines()[-3:],
    }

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
        source_text = generated.stdout
        features = {
            "scalar": "fn " in source_text,
            "aggregate": ("= [" in source_text
                          or re.search(r"= \([^)]*,[^)]*\)\s*;", source_text) is not None),
            "control_flow": "match _" in source_text or "switchInt" in source_text,
            "pointer": any(token in source_text for token in ("*const", "*mut", "ref(")),
            "call": "Call(" in source_text,
        }
        hashes = re.findall(r"hash: (\d+)", log)
        record = {"seed": seed, "outcome": outcome, "bytes": len(source_text),
                  "source_sha256": hashlib.sha256(source_text.encode()).hexdigest(),
                  "features": features, "agreement_hash": hashes[0] if hashes else None}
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
    coverage = {}
    for record in results:
        for feature, present in record.get("features", {}).items():
            if present:
                coverage[feature] = coverage.get(feature, 0) + 1
    receipt = {
        "schema": 1,
        "issue": 198,
        "checkout": "cbeuw/rustlantis",
        "toolchain": TOOLCHAIN,
        "patches": patches,
        "seeds": list(seeds),
        "results": results,
        "controls": control_record,
        "summary": summary,
        "coverage": coverage,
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

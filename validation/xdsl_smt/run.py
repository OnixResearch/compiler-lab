#!/usr/bin/env python3
"""Check pinned xDSL integer pairs and PDL rewrites."""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

SCHEMA = "compiler-lab.xdsl-smt-receipt/v1"
PROFILE_SCHEMA = "compiler-lab.xdsl-smt-profile/v1"
ROOT = Path(__file__).resolve().parent.parent.parent


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(command, timeout, cwd=None, env=None, stdin=None):
    return subprocess.run(
        command,
        cwd=cwd,
        env=env,
        input=stdin,
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tools-root", default=".tools/xdsl-smt")
    parser.add_argument("--source", default=".tools/xdsl-smt-src")
    parser.add_argument("--out", default="validation/xdsl_smt/receipt.json")
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--replay", default="")
    args = parser.parse_args()

    lane = Path(__file__).resolve().parent
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    tools = Path(args.tools_root)
    if not tools.is_absolute():
        tools = ROOT / tools
    source = Path(args.source)
    if not source.is_absolute():
        source = ROOT / source
    for name in ("xdsl-tv", "verify-pdl", "python", "z3"):
        if not (tools / "bin" / name).is_file():
            sys.exit(f"missing {tools / 'bin' / name}")
    profile = json.loads((lane / "profile.json").read_text())
    if profile.get("schema") != PROFILE_SCHEMA:
        sys.exit("unexpected profile schema")

    work = ROOT / "runs" / "xdsl-smt"
    work.mkdir(parents=True, exist_ok=True)
    versions = run(
        [
            str(tools / "bin" / "python"),
            "-c",
            "import importlib.metadata as m, z3\n"
            "print(m.version('xdsl-smt'))\n"
            "print(m.version('xdsl'))\n"
            "print(m.version('z3-solver'))\n"
            "print(z3.get_version_string())",
        ],
        args.timeout,
    )
    version_lines = versions.stdout.strip().splitlines()
    z3_version = run(
        [str(tools / "bin" / "z3"), "--version"], args.timeout
    ).stdout.strip()
    if "4.15.1" not in z3_version:
        sys.exit(f"z3 version mismatch: {z3_version}")
    source_head = run(
        ["git", "-C", str(source), "rev-parse", "HEAD"], args.timeout
    ).stdout.strip()
    source_status = run(
        ["git", "-C", str(source), "status", "--porcelain"], args.timeout
    ).stdout.strip()
    if source_head != profile["release"]["commit"]:
        sys.exit(f"source pin mismatch: {source_head}")
    if source_status:
        sys.exit("source checkout is not clean")

    pairs = []
    for case in profile["pairs"]:
        before = lane / case["before"]
        after = lane / case["after"]
        command = [
            str(tools / "bin" / "xdsl-tv"),
            "-opt",
            str(before),
            str(after),
        ]
        try:
            result = run(command, args.timeout)
        except subprocess.TimeoutExpired:
            pairs.append({"name": case["name"], "outcome": "timeout"})
            continue
        smt_path = work / f"{case['name']}.smt"
        smt_path.write_text(result.stdout)
        if result.returncode != 0:
            pairs.append(
                {
                    "name": case["name"],
                    "outcome": "tool-failure",
                    "command": command,
                    "stderr": result.stderr.strip().splitlines()[-2:],
                }
            )
            continue
        check = run(
            [str(tools / "bin" / "python"), str(lane / "smt_check.py")],
            args.timeout,
            stdin=result.stdout,
        )
        lines = check.stdout.strip().splitlines()
        if check.returncode != 0:
            observed = "rejected"
        else:
            observed = lines[0] if lines else "unknown"
        pairs.append(
            {
                "name": case["name"],
                "outcome": "checked",
                "command": command,
                "smt": str(smt_path.relative_to(ROOT)),
                "smt_sha256": digest(smt_path),
                "observed": observed,
                "expected": case["expected"],
                "match": observed == case["expected"],
                "model": lines[1:],
            }
        )
        if case.get("witness"):
            first, second = case["witness"]["input"]
            before = (first + second) % (1 << 32)
            after = first
            pairs[-1]["witness"] = {
                "input": [first, second],
                "before": before,
                "after": after,
                "differ": before != after,
            }

    pdl = []
    pdl_env = os.environ.copy()
    pdl_env["PATH"] = str(tools / "bin") + os.pathsep + pdl_env.get("PATH", "")
    for case in profile["pdl"]:
        if case["required_bitwidth"] > case["max_bitwidth"]:
            pdl.append(
                {
                    "name": case["name"],
                    "outcome": "skipped",
                    "observed": "skipped",
                    "expected": case["expected"],
                    "match": case["expected"] == "skipped",
                }
            )
            continue
        path = source / case["source"]
        text = path.read_text()
        transform = case.get("transform", "none")
        if transform == "first-pattern":
            starts = [match.start() for match in re.finditer(r"pdl\.pattern", text)]
            text = text[: starts[0]] + text[starts[0] : starts[1]] + text.rstrip()[-1] + "\n"
        elif transform.startswith("replace:"):
            _, old, new = transform.split(":", 2)
            text = text.replace(old, new)
        names = set(re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"\s*=', text))
        unexpected = sorted(names - set(profile["attributes"]))
        copy = work / f"{case['name']}.mlir"
        copy.write_text(text)
        command = [
            str(tools / "bin" / "verify-pdl"),
            str(copy),
            "-opt",
            "-max-bitwidth",
            str(case["max_bitwidth"]),
        ]
        try:
            result = run(command, args.timeout, env=pdl_env)
        except subprocess.TimeoutExpired:
            pdl.append({"name": case["name"], "outcome": "timeout"})
            continue
        out_path = work / f"{case['name']}.out"
        err_path = work / f"{case['name']}.err"
        out_path.write_text(result.stdout)
        err_path.write_text(result.stderr)
        output = result.stdout + result.stderr
        count = result.stdout.count("Verifying pattern")
        if unexpected:
            observed = "rejected"
        elif "UNSOUND" in output:
            observed = "unsound"
        elif transform.endswith("fptosi") and result.returncode != 0:
            observed = "unsupported"
        elif count < case["required_patterns"]:
            observed = "omitted"
        elif result.returncode != 0:
            observed = "tool-failure"
        else:
            observed = "sound"
        pdl.append(
            {
                "name": case["name"],
                "outcome": "checked",
                "command": command,
                "attributes": sorted(names),
                "unexpected_attributes": unexpected,
                "output": str(out_path.relative_to(ROOT)),
                "output_sha256": digest(out_path),
                "stderr_sha256": digest(err_path),
                "output_tail": output.strip().splitlines()[-3:],
                "observed": observed,
                "expected": case["expected"],
                "match": observed == case["expected"],
            }
        )

    malformed = None
    try:
        result = run(
            [
                str(tools / "bin" / "xdsl-tv"),
                str(lane / "fixtures" / "pair-malformed.xdsl"),
                str(lane / "fixtures" / "pair-after.xdsl"),
            ],
            args.timeout,
        )
        malformed = "malformed" if result.returncode != 0 else "accepted"
    except subprocess.TimeoutExpired:
        malformed = "timeout"

    missing_env = os.environ.copy()
    missing_env["PATH"] = "/usr/bin:/bin"
    missing = run(
        [
            str(tools / "bin" / "verify-pdl"),
            str(source / profile["pdl"][0]["source"]),
            "-opt",
        ],
        args.timeout,
        env=missing_env,
    )
    missing_z3 = "unavailable" if missing.returncode != 0 else "accepted"

    try:
        run(
            [
                str(tools / "bin" / "xdsl-tv"),
                str(lane / "fixtures" / "pair-before.xdsl"),
                str(lane / "fixtures" / "pair-after.xdsl"),
            ],
            0.001,
        )
        timeout = "accepted"
    except subprocess.TimeoutExpired:
        timeout = "timeout"

    controls = {
        "malformed": malformed,
        "missing_z3": missing_z3,
        "timeout": timeout,
    }
    summary = {
        "pairs": len(pairs),
        "pairs_matching": sum(1 for pair in pairs if pair.get("match")),
        "pdl": len(pdl),
        "pdl_matching": sum(1 for case in pdl if case.get("match")),
        "controls": controls,
    }
    summary["status"] = (
        "pass"
        if summary["pairs_matching"] == summary["pairs"]
        and summary["pdl_matching"] == summary["pdl"]
        and malformed == "malformed"
        and missing_z3 == "unavailable"
        and timeout == "timeout"
        else "fail"
    )

    fixtures = {}
    for path in sorted((lane / "fixtures").glob("*.xdsl")):
        fixtures[str(path.relative_to(lane))] = digest(path)

    receipt = {
        "schema": SCHEMA,
        "release": {
            **profile["release"],
            "source_head": source_head,
            "source_clean": not source_status,
        },
        "profile_sha256": digest(lane / "profile.json"),
        "trust": {
            "parser": "xdsl-smt parser",
            "model": "xdsl-smt pair and PDL lowering",
            "solver": "z3 4.15.1.0",
            "kernel_proof": "none",
            "sampled_execution": "none",
            "assumptions": [
                "The parser and lowering are not proved.",
                "The solver and its model are trusted.",
                "Finite widths do not prove all widths.",
            ],
        },
        "tools": {
            "xdsl_tv_sha256": digest(tools / "bin" / "xdsl-tv"),
            "verify_pdl_sha256": digest(tools / "bin" / "verify-pdl"),
            "z3_sha256": digest(tools / "bin" / "z3"),
            "z3_version": z3_version,
            "versions": version_lines,
        },
        "fixtures": fixtures,
        "pairs": pairs,
        "pdl": pdl,
        "controls": controls,
        "summary": summary,
        "limits": profile["limits"],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    if args.replay:
        previous = json.loads(Path(args.replay).read_text())
        checks = {
            "schema": previous.get("schema") == SCHEMA,
            "release": previous.get("release") == receipt["release"],
            "profile_sha256": previous.get("profile_sha256") == receipt["profile_sha256"],
            "tools": previous.get("tools") == receipt["tools"],
            "fixtures": previous.get("fixtures") == fixtures,
            "pairs": previous.get("pairs") == pairs,
            "pdl": previous.get("pdl") == pdl,
            "controls": previous.get("controls") == controls,
            "summary": previous.get("summary") == summary,
        }
        ok = all(checks.values())
        print(f"replay: {ok}, checks={checks}")
        if not ok:
            sys.exit(1)
    print(
        f"xDSL SMT: {summary['pairs_matching']}/{summary['pairs']} pairs, "
        f"{summary['pdl_matching']}/{summary['pdl']} PDL, "
        f"controls={controls}, status={summary['status']}"
    )
    print(f"wrote {out}")
    if summary["status"] != "pass":
        sys.exit(1)


if __name__ == "__main__":
    main()

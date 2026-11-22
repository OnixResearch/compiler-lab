#!/usr/bin/env python3
"""Run the pinned Dive arm on the retained TLA+ protocol models."""

import argparse
import datetime as dt
import json
import platform
import subprocess
import sys
from pathlib import Path

DIVE_REVISION = "94cbbed9ae02ad3d30bbe2191bd2619a839b8795"
DIVE_VERSION = "0.1.0"

CASES = [
    {
        "name": "repair-safe",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptance.cfg",
        "expect": {"verdict": "success", "distinct": 1280, "generated": 4583},
    },
    {
        "name": "repair-unsafe",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceUnsafe.cfg",
        "expect": {"verdict": "success", "distinct": 1675, "generated": 5466},
    },
    {
        "name": "repair-clause-frozen-claims",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceFrozenClaims.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 2, "property": "AcceptedRequiresFrozenClaims"},
    },
    {
        "name": "repair-clause-executable-policy",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceExecutablePolicy.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 2, "property": "AcceptedRequiresExecutablePolicy"},
    },
    {
        "name": "repair-clause-candidate-identity",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceCandidateIdentity.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 2, "property": "AcceptedRequiresCandidateIdentity"},
    },
    {
        "name": "repair-clause-both-verifiers",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceBothVerifiers.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 2, "property": "AcceptedRequiresBothVerifiers"},
    },
    {
        "name": "repair-clause-assumption-audit",
        "spec": "RepairAcceptance.tla",
        "config": "RepairAcceptanceAssumptionAudit.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 2, "property": "AcceptedRequiresAssumptionAudit"},
    },
    {
        "name": "cache-executable",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionSafety.cfg",
        "expect": {"verdict": "success", "distinct": 583},
    },
    {
        "name": "cache-library",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionLibrarySafety.cfg",
        "expect": {"verdict": "success", "distinct": 548},
    },
    {
        "name": "cache-stale-count",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionStaleCount.cfg",
        "expect": {"verdict": "success", "distinct": 635},
    },
    {
        "name": "cache-stale-clause",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionStale.cfg",
        "expect": {"verdict": "invariant-violation", "property": "SuccessfulResultMatchesInputs"},
    },
    {
        "name": "cache-executable-temporal",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionTemporal.cfg",
        "expect": {"verdict": "success", "distinct": 583},
    },
    {
        "name": "cache-library-temporal",
        "spec": "CacheDecision.tla",
        "config": "CacheDecisionLibraryTemporal.cfg",
        "expect": {"verdict": "success", "distinct": 548},
    },
    {
        "name": "concurrent-2x2",
        "spec": "ConcurrentBuildCache.tla",
        "config": "ConcurrentBuildCache.cfg",
        "expect": {"verdict": "success", "distinct": 7628, "generated": 12228},
    },
    {
        "name": "concurrent-2x3",
        "spec": "ConcurrentBuildCache.tla",
        "config": "ConcurrentBuildCache23.cfg",
        "expect": {"verdict": "success", "distinct": 35549, "generated": 60452},
    },
    {
        "name": "concurrent-3x2",
        "spec": "ConcurrentBuildCache.tla",
        "config": "ConcurrentBuildCache32.cfg",
        "expect": {"verdict": "success", "distinct": 270354, "generated": 535966},
    },
    {
        "name": "unsealed-clauses",
        "spec": "ConcurrentBuildCache.tla",
        "config": "ConcurrentBuildCacheUnsealed.cfg",
        "expect": {"verdict": "invariant-violation", "depth": 6, "property": "UnsealedEntryNotPublished"},
    },
    {
        "name": "unsealed-no-invariant",
        "spec": "ConcurrentBuildCache.tla",
        "config": "ConcurrentBuildCacheUnsealedNoInvariant.cfg",
        "expect": {"verdict": "success", "distinct": 10296, "generated": 16312},
    },
]


def git_head(root):
    try:
        return subprocess.run(
            ["git", "-C", str(root), "rev-parse", "HEAD"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def run_case(dive, root, case):
    spec = root / case["spec"]
    config = root / case["config"]
    command = [
        str(dive),
        "check",
        str(spec),
        "--config",
        str(config),
        "--workers",
        "1",
        "--compat=tlc",
        "--output",
        "json",
    ]
    result = subprocess.run(command, capture_output=True, text=True)
    try:
        report = json.loads(result.stdout)
    except json.JSONDecodeError:
        report = {}
    statistics = report.get("statistics", {})
    observed = {
        "verdict": report.get("verdict"),
        "distinct": statistics.get("distinct"),
        "generated": statistics.get("generated"),
        "depth": statistics.get("depth"),
        "property": report.get("property"),
        "exit_code": result.returncode,
    }
    match = all(observed.get(key) == value for key, value in case["expect"].items())
    return {
        "name": case["name"],
        "spec": case["spec"],
        "config": case["config"],
        "command": " ".join(command),
        "expect": case["expect"],
        "observed": observed,
        "match": match,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dive", required=True, type=Path, help="dive 0.1.0 binary")
    parser.add_argument("--out", type=Path, default=Path(__file__).with_name("receipt.json"))
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    if not args.dive.is_file():
        raise SystemExit(f"cannot read the Dive binary at {args.dive}")
    version = subprocess.run(
        [str(args.dive), "--version"], capture_output=True, text=True
    ).stdout.strip()
    if DIVE_VERSION not in version or DIVE_REVISION[:8] not in version:
        raise SystemExit(f"unexpected Dive version: {version}")
    cases = [run_case(args.dive, root, case) for case in CASES]
    receipt = {
        "schema": 1,
        "compiler_lab_revision": git_head(root.parent.parent),
        "tool": {
            "name": "dive",
            "version": version,
            "pinned_version": DIVE_VERSION,
            "revision": DIVE_REVISION,
            "build": "source build with the mimalloc global allocator removed for the macOS link",
        },
        "host": {
            "platform": platform.platform(),
            "machine": platform.machine(),
        },
        "command": "dive check <spec> --config <cfg> --workers 1 --compat=tlc --output json",
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "cases": cases,
        "all_match": all(case["match"] for case in cases),
        "limitations": [
            "The hand translation keeps the Stateright action and invariant names.",
            "The Dive counts agree with the Stateright and Veil counts at the retained bounds.",
            "A Dive verdict is a bounded model-check result, not a Verus proof.",
            "The macOS source build removes the mimalloc global allocator to link with the local toolchain.",
            "The cache Bind guard uses LET-bound next values. A guard that reads primed values in the same action loses states in Dive 0.1.0.",
            "The cache temporal check assumes weak fairness of Next. The Stateright eventually property has no stuttering runs.",
            "The default lanes stay unchanged.",
        ],
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    for case in cases:
        status = "match" if case["match"] else "mismatch"
        observed = case["observed"]
        print(
            f"{case['name']}: {status} "
            f"{observed['verdict']} {observed['distinct']}/{observed['generated']} "
            f"depth {observed['depth']} {observed['property'] or ''}".rstrip()
        )
    if not receipt["all_match"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

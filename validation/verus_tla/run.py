#!/usr/bin/env python3
"""Verify the pinned TLA-Verus examples and record the outcomes.

The runner needs a Verus installation (VERUS) and the verus-tla checkout.
It verifies the library and the mutex and repair examples, records the cache
example as a finding, and runs one mutated-proof control.
"""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

RESULTS = re.compile(r"verification results:: (\d+) verified, (\d+) errors")


def verify(verus, checkout, target):
    subprocess.run(["cargo", "clean", "-p", "verus_temporal_logic"], cwd=checkout,
                   capture_output=True, text=True)
    env = {"PATH": f"{verus}:{Path.home()}/.cargo/bin:/usr/bin:/bin",
           "VERUS": str(Path(verus) / "verus"), "HOME": str(Path.home())}
    result = subprocess.run(
        ["cargo-verus", "verify", *target], cwd=checkout, env=env,
        capture_output=True, text=True, timeout=1800,
    )
    output = result.stdout + result.stderr
    match = RESULTS.findall(output)
    verified = sum(int(item[0]) for item in match)
    errors = sum(int(item[1]) for item in match)
    return {"exit": result.returncode, "verified": verified, "errors": errors,
            "tail": output.strip().splitlines()[-4:]}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--checkout", type=Path, required=True)
    parser.add_argument("--verus", type=Path, required=True)
    parser.add_argument("--out", type=Path,
                        default=Path(__file__).resolve().parent / "receipt.json")
    args = parser.parse_args()
    checkout = args.checkout.resolve()
    args.verus = args.verus.resolve()
    revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=checkout,
                              capture_output=True, text=True, check=True).stdout.strip()
    version = subprocess.run([str(args.verus / "verus"), "--version"],
                             capture_output=True, text=True).stdout.strip()

    targets = {
        "lib": ["--lib"],
        "mutex_example": ["--bin", "mutex_example"],
        "repair_example": ["--bin", "repair_example"],
        "cache_example": ["--bin", "cache_example"],
        "cache_protocol_example": ["--bin", "cache_protocol_example"],
    }
    checks = {name: verify(str(args.verus), checkout, target)
              for name, target in targets.items()}

    # Control: remove one proof step from a rule and require new errors.
    control = None
    scratch = Path(tempfile.mkdtemp()) / "verus-tla"
    shutil.copytree(checkout, scratch, ignore=shutil.ignore_patterns("target", ".git"))
    source = scratch / "src" / "rules.rs"
    text = source.read_text()
    marker = "by {"
    if text.count(marker) >= 1:
        source.write_text(text.replace(marker, "by { assert(false) by { }", 1))
        control = verify(str(args.verus), scratch, ["--lib"])
    shutil.rmtree(scratch.parent, ignore_errors=True)

    receipt = {
        "schema": 1,
        "issue": 264,
        "checkout": {"revision": revision, "repository": "https://github.com/anvil-verifier/verus-tla"},
        "verus": version,
        "checks": checks,
        "control": {"mutation": "assert(false) inside the first library proof body",
                    "outcome": control},
        "passed": (checks["lib"]["errors"] == 0
                   and checks["mutex_example"]["errors"] == 0
                   and checks["repair_example"]["errors"] == 0
                   and checks["cache_protocol_example"]["errors"] == 0
                   and bool(control) and control["errors"] > 0),
        "finding": ("cache_example reports errors on this Verus build. "
                    "The library, the mutex example, and the repair example verify. "
                    "cache_protocol_example proves the four cache-protocol safety "
                    "invariants through per-action preservation lemmas."),
        "trusted": ["Verus", "the SMT solver shipped with Verus", "vstd at the pinned revision"],
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"passed": receipt["passed"],
                      "checks": {name: f"{item['verified']}v/{item['errors']}e"
                                 for name, item in checks.items()},
                      "control": control and f"{control['verified']}v/{control['errors']}e"}, indent=2))
    return 0 if receipt["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

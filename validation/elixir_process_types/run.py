#!/usr/bin/env python3
"""Run the pinned Elixir process-types prototype, default off."""

import argparse
import datetime as dt
import json
import os
import platform
import re
import subprocess
import sys
from pathlib import Path

PROTOTYPE_REVISION = "2cda5f21a99f5d6f92004be6da0d498c36fb6add"
PROTOTYPE_VERSION = "0.2.0"
VENDOR_REVISION = "3db494d4039b5786e92167cc18368aa4ba36733f"
ELIXIR_SERIES = "1.20.4"
EXPECTED_PASSED = 239
EXPECTED_EXCLUDED = 1
EXPECTED_ERROR_LINES = [55, 56, 57, 58]


def run(command, cwd, env):
    return subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)


def git_head(path):
    result = run(["git", "rev-parse", "HEAD"], path, os.environ.copy())
    return result.stdout.strip() if result.returncode == 0 else None


def error_lines(text):
    return sorted(
        int(match.group(1))
        for match in re.finditer(r"server_errors\.exs:(\d+): error:", text)
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--elixir", required=True, type=Path, help="Elixir 1.20.4 bin/elixir")
    parser.add_argument("--prototype", required=True, type=Path)
    parser.add_argument(
        "--out",
        type=Path,
        default=Path(__file__).with_name("receipt.json"),
    )
    args = parser.parse_args()
    elixir = args.elixir.resolve()
    prototype = args.prototype.resolve()
    bin_dir = elixir.parent
    mix = bin_dir / "mix"
    if not elixir.is_file() or not mix.is_file():
        raise SystemExit("The Elixir bin directory needs elixir and mix")
    env = os.environ.copy()
    env["PATH"] = f"{bin_dir}{os.pathsep}{env.get('PATH', '')}"
    version = run([str(elixir), "--version"], prototype, env).stdout.strip()
    if ELIXIR_SERIES not in version:
        raise SystemExit(f"Unexpected Elixir version: {version}")
    head = git_head(prototype)
    if head != PROTOTYPE_REVISION:
        raise SystemExit(f"Unexpected prototype revision: {head}")
    test = run([str(mix), "test"], prototype, env)
    suite = re.search(r"Result: (\d+) passed, (\d+) excluded", test.stdout)
    suite_result = {
        "exit_code": test.returncode,
        "passed": int(suite.group(1)) if suite else None,
        "excluded": int(suite.group(2)) if suite else None,
    }
    accepted = run(
        [str(mix), "typecheck", "examples/server_decorated.exs"], prototype, env
    )
    rejected = run(
        [str(mix), "typecheck", "examples/server_errors.exs"], prototype, env
    )
    rejected_text = rejected.stdout + rejected.stderr
    observed_lines = error_lines(rejected_text)
    cases = {
        "test_suite": {
            "expect": {"exit_code": 0, "passed": EXPECTED_PASSED, "excluded": EXPECTED_EXCLUDED},
            "observed": suite_result,
        },
        "accepted": {
            "file": "examples/server_decorated.exs",
            "expect": {"exit_code": 0, "marker": True},
            "observed": {
                "exit_code": accepted.returncode,
                "marker": "server_decorated.exs: ok" in accepted.stdout,
            },
        },
        "rejected": {
            "file": "examples/server_errors.exs",
            "expect": {"exit_code": 1, "error_lines": EXPECTED_ERROR_LINES},
            "observed": {"exit_code": rejected.returncode, "error_lines": observed_lines},
        },
    }
    for case in cases.values():
        case["match"] = case["expect"] == case["observed"]
    receipt = {
        "schema": 1,
        "compiler_lab_revision": git_head(Path(__file__).resolve().parent.parent.parent),
        "paper": {
            "arxiv": "2611.26563",
            "version": 1,
            "title": "You Have Mail: Set-Theoretic Types for Actors",
        },
        "pins": {
            "prototype": {
                "repository": "https://github.com/castagnag/elixir-process-types",
                "revision": PROTOTYPE_REVISION,
                "version": PROTOTYPE_VERSION,
                "license": "Apache-2.0",
            },
            "vendor": {
                "repository": "https://github.com/gldubc/elixir",
                "revision": VENDOR_REVISION,
            },
            "elixir": {
                "series": ELIXIR_SERIES,
                "version": version.splitlines()[-1] if version else None,
                "requirement": "~> 1.20.4",
            },
        },
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "commands": [
            "mix test",
            "mix typecheck examples/server_decorated.exs",
            "mix typecheck examples/server_errors.exs",
        ],
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "cases": cases,
        "all_match": all(case["match"] for case in cases.values()),
        "limitations": [
            "The prototype checks types and never runs the program.",
            "The run uses the authors' test suite and two pinned examples.",
            "The HEX dependency fetch reports security advisories for the prototype dependencies.",
            "The authors' timing figures are not pass or fail targets.",
            "The arm is default off and does not add an Elixir comparison lane.",
        ],
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    for name, case in cases.items():
        status = "match" if case["match"] else "mismatch"
        print(f"{name}: {status} {case['observed']}")
    return 0 if receipt["all_match"] else 1


if __name__ == "__main__":
    sys.exit(main())

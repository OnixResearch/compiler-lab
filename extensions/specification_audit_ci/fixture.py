#!/usr/bin/env python3
"""Create a local pull-request ref pair and execute the real statement auditor."""

import argparse
import json
from pathlib import Path
import subprocess
import sys

import audit

ROOT = Path(__file__).resolve().parents[2]


def command(repo, *args):
    return subprocess.check_output(["/usr/bin/git", "-c", "core.hooksPath=/dev/null",
                                    "-c", "core.fsmonitor=false", "-C", str(repo), *args],
                                   env=audit.environment("/nonexistent")).decode().strip()


def create(root, catalog, fixture="logical-rearrangement"):
    root = Path(root).resolve()
    root.mkdir(parents=True, exist_ok=False)
    repo = root / "pull-request"
    repo.mkdir()
    command(repo, "init", "--initial-branch=base")
    command(repo, "config", "user.name", "Local specification fixture")
    command(repo, "config", "user.email", "fixture@localhost")
    pair = audit.check_catalog(catalog)[fixture]
    mapping = {"schema": 1, "profile": audit.PROFILE, "base_revision": "self", "obligations": [{
        "id": "contract.result", "base_id": "contract.result", "path": "Result.lean",
        "declaration": "reference", "contract": "contract.json", "harness": "harness.json",
        "claim": "equivalent", "fixture": fixture,
    }]}
    (repo / "Result.lean").write_bytes(audit.source(pair, "reference"))
    audit.save(repo / "contract.json", {"schema": 1, "id": "contract.result", "statement": pair["reference"]})
    audit.save(repo / "harness.json", {"schema": 1, "kind": "formal-statement", "obligations": ["contract.result"]})
    audit.save(repo / ".spec-audit.json", mapping)
    command(repo, "add", ".")
    command(repo, "commit", "-m", "Define the immutable base obligation")
    base = command(repo, "rev-parse", "HEAD")
    command(repo, "checkout", "-b", "candidate")
    mapping["base_revision"] = base
    mapping["obligations"][0]["declaration"] = "candidate"
    (repo / "Result.lean").write_bytes(audit.source(pair, "candidate"))
    audit.save(repo / "contract.json", {"schema": 1, "id": "contract.result", "statement": pair["candidate"]})
    audit.save(repo / ".spec-audit.json", mapping)
    command(repo, "add", ".")
    command(repo, "commit", "-m", "Reformulate the formal contract")
    head = command(repo, "rev-parse", "HEAD")
    command(repo, "update-ref", "refs/pull/1/head", head)
    audit.save(root / "pull-request.json", {
        "schema": 1, "event": "pull_request", "local_only": True,
        "base": {"sha": base, "ref": "base"}, "head": {"sha": head, "ref": "refs/pull/1/head"},
        "changed_paths": command(repo, "diff", "--name-only", base, head).splitlines(),
    })
    return repo, base, head


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--lab", type=Path, default=ROOT / "target/debug/compiler-lab")
    parser.add_argument("--semanteq-root", type=Path, default=ROOT / ".tools/semanteq")
    parser.add_argument("--lean-recheck", type=Path, default=ROOT / ".tools/lean-recheck/profiles.json")
    parser.add_argument("--fixture", default="logical-rearrangement")
    args = parser.parse_args()
    catalog = ROOT / "tests/fixtures/statement-audit/manifest.json"
    repo, base, head = create(args.out, audit.load(catalog), args.fixture)
    policy = args.out.resolve() / "trusted"
    wrapper = Path(__file__).with_name("audit.py")
    commands = [
        [sys.executable, str(wrapper), "freeze", "--repo", str(repo), "--base", base,
         "--catalog", str(catalog), "--driver", str(ROOT / "src/validation/statement_audit/Audit.lean"),
         "--lab", str(args.lab.resolve()), "--semanteq-root", str(args.semanteq_root.resolve()),
         "--lean-recheck", str(args.lean_recheck.resolve()), "--out", str(policy)],
        [sys.executable, str(wrapper), "audit", "--repo", str(repo), "--head", head,
         "--policy", str(policy / "policy.json"), "--worker-boundary", "token-free-ephemeral-worker-v1",
         "--out", str(args.out.resolve() / "evidence")],
    ]
    audit.save(args.out / "commands.json", {"commands": commands})
    for invocation in commands:
        result = subprocess.run(invocation, check=False)
        if result.returncode:
            return result.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main())

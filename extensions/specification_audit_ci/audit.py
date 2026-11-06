#!/usr/bin/env python3
"""Audit immutable obligation maps through the pinned statement-audit CLI."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import signal
import subprocess
import sys
import tempfile

PROFILE = "compiler-lab-fixed-statements-v1"
LEAN = "leanprover/lean4:v4.30.0-rc1"
SEMANTEQ = "f92767000e14d11744580946980cf874324f5d19"
MATHLIB = "0c154d67103f74be3a0f2c509f72ccbf5be9f2a7"
IMPORTS = ["Mathlib.Data.Nat.Basic", "Mathlib.Data.Int.Basic"]
CONFIGURATION = {
    "profile": "isolated-shadow-v1", "strict": True, "depth": 1,
    "lemma_cap": 24, "state_cap": 24, "discovery_budget": 64,
    "arm_budget": 80, "deep_level_budget": 1000000, "heartbeats": 100000,
    "pair_timeout_seconds": 20, "max_environments": 1, "disabled_audits": [],
    "imports": IMPORTS, "allowed_axioms": ["propext", "Classical.choice", "Quot.sound"],
    "assumed_placeholder": "antecedent only",
}


class AuditError(ValueError):
    """The audit cannot establish equivalence."""


def require(condition, message):
    if not condition:
        raise AuditError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def decode(data):
    def unique(pairs):
        value = {}
        for key, item in pairs:
            require(key not in value, "Duplicate JSON field: " + key)
            value[key] = item
        return value
    return json.loads(data, object_pairs_hook=unique)


def load(path):
    return decode(Path(path).read_bytes())


def save(path, value):
    Path(path).write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def environment(home, lean_recheck=None):
    values = {"PATH": os.defpath, "HOME": str(home), "TMPDIR": str(home),
              "TMP": str(home), "TEMP": str(home), "LANG": "C.UTF-8",
              "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
              "GIT_NO_REPLACE_OBJECTS": "1", "GIT_TERMINAL_PROMPT": "0"}
    if lean_recheck is not None:
        values["COMPILER_LAB_LEAN_RECHECK"] = str(lean_recheck)
    return values


def git(repo, *arguments):
    command = ["/usr/bin/git", "--no-replace-objects", "-c", "core.hooksPath=/dev/null",
               "-c", "core.fsmonitor=false", "-C", str(repo), *arguments]
    result = subprocess.run(command, env=environment("/nonexistent"), capture_output=True,
                            check=False, timeout=30)
    require(result.returncode == 0, "Git object access failed: " + result.stderr.decode(errors="replace"))
    return result.stdout


def revision(repo, value):
    require(isinstance(value, str) and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", value),
            "Use a complete immutable Git revision")
    require(git(repo, "rev-parse", "--verify", value + "^{commit}").decode().strip() == value,
            "The revision is not a commit")
    return value


def safe_path(value):
    require(isinstance(value, str) and value and "\\" not in value and "\x00" not in value,
            "Invalid repository path")
    path = PurePosixPath(value)
    require(not path.is_absolute() and str(path) == value and ".." not in path.parts,
            "Invalid repository path")
    return value


def tree(repo, rev):
    entries = {}
    for entry in git(repo, "ls-tree", "-rz", "--full-tree", rev).split(b"\x00"):
        if not entry:
            continue
        meta, name = entry.split(b"\t", 1)
        mode, kind, oid = meta.decode().split()
        name = name.decode("utf-8")
        entries[name] = (mode, kind, oid)
    return entries


def blob(repo, entries, path):
    path = safe_path(path)
    require(path in entries, "Missing repository file: " + path)
    mode, kind, oid = entries[path]
    require(kind == "blob" and mode == "100644", "Only regular non-executable files are supported: " + path)
    data = git(repo, "cat-file", "blob", oid)
    require(len(data) <= 1024 * 1024, "The repository file exceeds the input limit")
    return data


def manifest(value):
    require(isinstance(value, dict) and set(value) == {"schema", "profile", "base_revision", "obligations"},
            "Invalid obligation manifest fields")
    require(type(value["schema"]) is int and value["schema"] == 1 and value["profile"] == PROFILE,
            "Unsupported proof profile. Lean 4.33 is unsupported")
    rows = value["obligations"]
    require(isinstance(rows, list) and rows, "Missing obligations")
    ids = set()
    paths = set()
    for row in rows:
        require(isinstance(row, dict) and set(row) == {
            "id", "base_id", "path", "declaration", "contract", "harness", "claim", "fixture"},
            "Invalid obligation fields")
        require(all(isinstance(item, str) and item for item in row.values()), "Empty obligation identity")
        require(row["id"] not in ids and row["path"] not in paths, "Duplicate obligation identity")
        require(row["claim"] in {"equivalent", "intentional"}, "Unknown review claim")
        for key in ["path", "contract", "harness"]:
            safe_path(row[key])
        require(row["path"].endswith(".lean"), "A formal obligation must use a Lean source file")
        ids.add(row["id"])
        paths.add(row["path"])
    return {row["id"]: row for row in rows}


def inventory(entries, rows):
    require({path for path in entries if path.endswith(".lean")} == {row["path"] for row in rows.values()},
            "The closed Lean inventory differs from the obligation map")


def source(fixture, role):
    header = "".join("import " + item + "\n" for item in IMPORTS)
    return (header + "\ntheorem " + role + " : " + fixture[role] + " := by sorry\n").encode()


def outside(path, repo):
    path = Path(path).resolve()
    require(not path.is_relative_to(repo) and not repo.is_relative_to(path),
            "Trusted or evidence paths overlap the candidate repository")
    return path


def check_catalog(catalog):
    require(catalog.get("schema") == 1 and catalog.get("profile") == "isolated-shadow-v1"
            and catalog.get("lean") == LEAN and catalog.get("semanteq") == SEMANTEQ
            and catalog.get("mathlib") == MATHLIB and catalog.get("imports") == IMPORTS,
            "Unsupported compiler fixture catalog")
    rows = catalog.get("cases")
    require(isinstance(rows, list) and rows, "The fixed statement catalog is absent")
    require(len({row["id"] for row in rows}) == len(rows), "Duplicate fixture")
    return {row["id"]: row for row in rows}


def freeze(args):
    repo = args.repo.resolve(strict=True)
    destination = outside(args.out, repo)
    require(not destination.exists(), "Use a new policy directory")
    rev = revision(repo, args.base)
    entries = tree(repo, rev)
    map_data = blob(repo, entries, args.manifest)
    base_map = decode(map_data)
    rows = manifest(base_map)
    require(base_map["base_revision"] == "self", "The base manifest must use the self revision marker")
    inventory(entries, rows)
    catalog_path = outside(args.catalog, repo)
    catalog = load(catalog_path)
    fixtures = check_catalog(catalog)
    checker = outside(args.lab, repo).resolve(strict=True)
    runtime = outside(args.semanteq_root, repo).resolve(strict=True)
    driver = outside(args.driver, repo).resolve(strict=True)
    recheck = outside(args.lean_recheck, repo).resolve(strict=True)
    require(recheck.is_file(), "The independent Lean checker profiles are absent")
    profiles = load(recheck)
    require(profiles.get("schema") == 2 and isinstance(profiles.get("profiles"), dict)
            and profiles["profiles"] and LEAN in profiles["profiles"],
            "Unsupported independent Lean checker profile schema")
    setup = load(runtime / "setup.json")
    require(setup.get("lean_toolchain") == LEAN and setup.get("semanteq") == SEMANTEQ
            and setup.get("mathlib") == MATHLIB, "The runtime profile differs")
    frozen = {}
    for key, row in rows.items():
        require(row["fixture"] in fixtures and row["declaration"] == "reference"
                and row["base_id"] == key, "The base declaration has no fixed reference")
        data = blob(repo, entries, row["path"])
        require(data == source(fixtures[row["fixture"]], "reference"),
                "The base source differs from its fixed auditor reference")
        frozen[key] = {"mapping": row, "source": data.decode(), "files": {
            name: {"path": row[name], "sha256": sha(blob(repo, entries, row[name]))}
            for name in ["path", "contract", "harness"]}}
    destination.mkdir(parents=True)
    save(destination / "policy.json", {
        "schema": 1, "profile": PROFILE, "base_revision": rev,
        "manifest_path": safe_path(args.manifest), "base_manifest_sha256": sha(map_data),
        "base_manifest": base_map, "obligations": frozen, "catalog": catalog,
        "checker": {"path": str(checker), "sha256": file_sha(checker)},
        "driver_sha256": file_sha(driver), "runtime": str(runtime),
        "setup_sha256": file_sha(runtime / "setup.json"),
        "lean_recheck": {"path": str(recheck), "sha256": file_sha(recheck)},
        "isolation": "token-free-ephemeral-worker-v1",
    })
    print(str(destination / "policy.json"))


def linked(root, name):
    path = (root / safe_path(name)).resolve(strict=True)
    require(path.is_relative_to(root), "Evidence path escaped the run directory")
    return path


def validate_audit(root, fixture, policy, reference, candidate, exit_code):
    report = load(root / "report.json")
    require(exit_code == 0 and report.get("schema") == 1 and report.get("kind") == "statement_audit"
            and report.get("mode") == "shadow" and report.get("proof_status") == "not_evaluated"
            and report.get("repair_acceptance_changed") is False
            and report.get("independent_translation_validation") is False
            and report.get("passed") is True and report.get("audit_passed") is True
            and report.get("configuration") == CONFIGURATION,
            "The statement audit did not establish restricted equivalence")
    frozen = load(root / "frozen-manifest.json")
    require(frozen == policy["catalog"], "The checker uses a different frozen catalog")
    require(file_sha(root / "Audit.lean") == policy["driver_sha256"], "The checker driver identity differs")
    require(load(root / "tool-identity.json") == load(Path(policy["runtime"]) / "setup.json"),
            "The tool closure identity differs")
    cases = report.get("cases")
    require(isinstance(cases, list) and len(cases) == 1, "The audit case set differs")
    case = cases[0]
    require(case.get("id") == fixture and case.get("statement_audit") == "restricted_equivalence"
            and case.get("proof_status") == "not_evaluated", "The selected audit did not pass")
    evidence_path = linked(root, case["evidence"])
    evidence = load(evidence_path)
    request_path = linked(root, evidence["request"]["path"])
    request = load(request_path)
    require(request["id"] == fixture and request["configuration"] == CONFIGURATION
            and request["input_blake3"] == case["input_blake3"] == evidence["input_blake3"]
            and request["fixture_blake3"] == case["fixture_blake3"], "The audit input identity differs")
    native_path = linked(root, evidence["native"]["path"])
    native = load(native_path)
    require(native.get("schema") == 1 and native.get("id") == fixture
            and native.get("input_blake3") == case["input_blake3"]
            and native.get("configuration") == CONFIGURATION
            and native.get("reference_source") == reference
            and native.get("candidate_source") == candidate and native.get("refusals") == [],
            "The native evidence identity differs")
    search = native.get("search")
    require(search is None or search.get("verdict") in {"ExactMatch", "DefEq", "EquivalentRestricted"},
            "The proof search is not conclusive")
    directions = native.get("directions", [])
    require(len(directions) == 2 and {item["direction"] for item in directions} == {"ref_to_cand", "cand_to_ref"},
            "Both equivalence directions are necessary")
    modules_path = root / "cases" / fixture / "modules.json"
    closure = load(modules_path)
    require(closure, "The elaborated module closure is absent")
    for direction in directions:
        role = direction["elaborated"]
        verdict = direction["verdict"]
        require(role.get("roles_match") is True and role.get("antecedent_name") == "antecedent"
                and role.get("goal_name") == "goal" and role.get("local_declarations") == ["antecedent", "goal"]
                and all(role.get(key) for key in ["antecedent_type", "goal_type", "proof_term"])
                and set(role.get("axioms", [])) <= {"propext", "Classical.choice", "Quot.sound", "sorryAx"},
                "The elaborated declaration identity differs")
        require(verdict.get("verdict") == "PASS" and verdict.get("reasons") == []
                and verdict.get("assumed") == [] and verdict.get("ante") == "antecedent"
                and verdict.get("goal") == "goal"
                and verdict.get("flags") == len(verdict.get("flagDetails", []))
                and not any(flag.startswith(("axiom ", "severe: ")) for flag in verdict["flagDetails"]),
                "A direction failed its strict proof audit")
        require(direction.get("proof") and direction.get("fixture") and direction.get("modules"),
                "The complete proof evidence is absent")
        for module in direction["modules"]:
            require(module["name"] in closure and closure[module["name"]]["path"] == module["path"],
                    "The loaded module identity differs")
    process = load(linked(root, evidence["process"]["path"]))
    require(process.get("status") == "success" and process.get("exit_code") == 0,
            "The isolated audit process did not succeed")
    return {"report": str(root / "report.json"), "native": str(native_path),
            "report_sha256": file_sha(root / "report.json"), "native_sha256": file_sha(native_path),
            "evidence_sha256": file_sha(evidence_path), "modules_sha256": file_sha(modules_path),
            "request_sha256": file_sha(request_path), "fixture_blake3": case["fixture_blake3"],
            "input_blake3": case["input_blake3"], "elaborated": [item["elaborated"] for item in directions]}


def invoke(command, home, timeout, lean_recheck=None):
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        process = subprocess.Popen(command, env=environment(home, lean_recheck), cwd=home,
                                   stdout=stdout, stderr=stderr, start_new_session=True)
        try:
            code = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            raise AuditError("The CLI deadline expired")
        stdout.seek(0)
        stderr.seek(0)
        return code, stdout.read().decode(errors="replace"), stderr.read().decode(errors="replace")


def audit(args):
    repo = args.repo.resolve(strict=True)
    policy_path = outside(args.policy, repo).resolve(strict=True)
    policy = load(policy_path)
    require(policy.get("schema") == 1 and policy.get("profile") == PROFILE
            and policy.get("isolation") == "token-free-ephemeral-worker-v1", "Unsupported trusted policy")
    fixtures = check_catalog(policy["catalog"])
    checker = outside(policy["checker"]["path"], repo).resolve(strict=True)
    runtime = outside(policy["runtime"], repo).resolve(strict=True)
    recheck = outside(policy["lean_recheck"]["path"], repo).resolve(strict=True)
    require(recheck.is_file() and file_sha(recheck) == policy["lean_recheck"]["sha256"],
            "The independent Lean checker profiles changed or are absent")
    require(file_sha(checker) == policy["checker"]["sha256"]
            and file_sha(runtime / "setup.json") == policy["setup_sha256"], "A trusted checker identity changed")
    require(args.worker_boundary == policy["isolation"], "The real worker isolation boundary is not explicit")
    require((sys.platform == "darwin" and Path("/usr/bin/sandbox-exec").is_file())
            or (sys.platform.startswith("linux") and shutil.which("bwrap", path=os.defpath)),
            "The real statement-audit sandbox is unavailable")
    base = revision(repo, policy["base_revision"])
    head = revision(repo, args.head)
    base_tree = tree(repo, base)
    require(sha(blob(repo, base_tree, policy["manifest_path"])) == policy["base_manifest_sha256"],
            "The frozen base map is stale")
    head_tree = tree(repo, head)
    map_data = blob(repo, head_tree, policy["manifest_path"])
    candidate_map = decode(map_data)
    rows = manifest(candidate_map)
    require(candidate_map["base_revision"] == base, "The candidate base revision is stale")
    inventory(head_tree, rows)
    out = outside(args.out, repo)
    require(not out.exists(), "Use a new evidence directory")
    require(not checker.is_relative_to(out) and not runtime.is_relative_to(out)
            and not policy_path.is_relative_to(out), "Evidence overlaps trusted artifacts")
    out.mkdir(parents=True)
    review = None
    if args.review:
        review = load(outside(args.review, repo))
        require(review.get("schema") == 1 and review.get("policy_sha256") == file_sha(policy_path)
                and review.get("head_revision") == head and review.get("map_sha256") == sha(map_data)
                and isinstance(review.get("reviewer"), str) and review["reviewer"], "The review identity is stale")
    result = {"schema": 1, "kind": "specification_audit_ci", "profile": PROFILE,
              "base_revision": base, "head_revision": head, "policy_sha256": file_sha(policy_path),
              "map_sha256": sha(map_data), "checker": policy["checker"],
              "setup_sha256": policy["setup_sha256"], "lean_recheck": policy["lean_recheck"],
              "obligations": [], "passed": False,
              "equivalence": False, "review": review}
    matched = set()
    for index, (key, row) in enumerate(rows.items()):
        identity = {"id": key, "base_id": row["base_id"], "declaration": row["declaration"],
                    "claim": row["claim"], "fixture": row["fixture"], "files": {
                        name: {"path": row[name], "sha256": sha(blob(repo, head_tree, row[name]))}
                        for name in ["path", "contract", "harness"]}}
        result["obligations"].append(identity)
        old = policy["obligations"].get(row["base_id"])
        if old is None:
            identity.update(change="added", outcome="review_required")
            continue
        require(row["base_id"] not in matched, "Multiple candidates map to one base obligation")
        matched.add(row["base_id"])
        for name, frozen in old["files"].items():
            require(sha(blob(repo, base_tree, frozen["path"])) == frozen["sha256"], "A frozen reference is stale")
        identity["base_files"] = old["files"]
        renamed = key != row["base_id"] or row["path"] != old["mapping"]["path"]
        identity["change"] = "renamed" if renamed else "mapped"
        if row["claim"] == "intentional":
            identity.update(change="renamed" if renamed else "intentional", outcome="review_required")
            continue
        try:
            require(row["fixture"] in fixtures and row["declaration"] == "candidate",
                    "The candidate declaration has no supported fixed profile")
            fixture = fixtures[row["fixture"]]
            candidate = blob(repo, head_tree, row["path"])
            require(old["source"].encode() == source(fixture, "reference")
                    and candidate == source(fixture, "candidate"), "The exact fixed statement source differs")
            destination = out / ("audit-%04d" % index)
            with tempfile.TemporaryDirectory(prefix="spec-audit-home-") as home:
                command = [str(checker), "validate", "statement-audit", "--case", row["fixture"],
                           "--semanteq-root", str(runtime), "--timeout-ms", str(args.timeout_ms),
                           "--max-storage-mib", "512", "--min-free-mib", "128", "--check-lifecycle",
                           "--out", str(destination)]
                code, stdout, stderr = invoke(command, home, args.timeout_ms / 1000 + 120, recheck)
            save(out / ("command-%04d.json" % index), {"command": command, "exit_code": code,
                                                      "stdout": stdout, "stderr": stderr})
            identity["evidence"] = validate_audit(destination, row["fixture"], policy,
                                                  old["source"], candidate.decode(), code)
            identity["outcome"] = "review_required" if renamed else "restricted_equivalence"
        except (AuditError, OSError, ValueError, KeyError, TypeError) as error:
            identity.update(outcome="non_success", reason=str(error))
    for key, old in policy["obligations"].items():
        if key not in matched:
            result["obligations"].append({"id": key, "base_id": key, "change": "removed",
                                           "outcome": "review_required", "base_files": old["files"]})
    if review is not None:
        decisions = review.get("decisions")
        require(isinstance(decisions, list), "The review decision list is absent")
        seen = set()
        for decision in decisions:
            require(set(decision) == {"id", "change", "decision", "reason"}
                    and decision["decision"] in {"approve", "reject"} and decision["reason"],
                    "Invalid intentional-change review")
            pair = (decision["id"], decision["change"])
            require(pair not in seen, "Duplicate review decision")
            seen.add(pair)
            candidates = [item for item in result["obligations"] if (item["id"], item["change"]) == pair]
            require(len(candidates) == 1 and candidates[0]["outcome"] == "review_required",
                    "A review cannot replace failed proof evidence")
            candidates[0]["review_decision"] = decision
    require(file_sha(checker) == policy["checker"]["sha256"]
            and file_sha(runtime / "setup.json") == policy["setup_sha256"]
            and file_sha(recheck) == policy["lean_recheck"]["sha256"]
            and file_sha(policy_path) == result["policy_sha256"], "A trusted identity changed during the audit")
    result["equivalence"] = all(item["outcome"] == "restricted_equivalence" for item in result["obligations"])
    result["passed"] = result["equivalence"]
    save(out / "result.json", result)
    lines = ["# Specification audit", "", "Result: " + ("restricted equivalence" if result["passed"] else "non-success"),
             "", "Base: `" + base + "`", "Head: `" + head + "`", ""]
    for item in result["obligations"]:
        lines.append("- `" + item["id"] + "`: " + item["change"] + ", " + item["outcome"]
                     + (". [Evidence](" + Path(item["evidence"]["report"]).relative_to(out).as_posix() + ")"
                        if "evidence" in item else ""))
    (out / "summary.md").write_text("\n".join(lines) + "\n")
    print(json.dumps({"passed": result["passed"], "evidence": str(out / "result.json")}))
    return 0 if result["passed"] else 2


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    frozen = commands.add_parser("freeze")
    frozen.add_argument("--repo", type=Path, required=True)
    frozen.add_argument("--base", required=True)
    frozen.add_argument("--manifest", default=".spec-audit.json")
    frozen.add_argument("--catalog", type=Path, required=True)
    frozen.add_argument("--driver", type=Path, required=True)
    frozen.add_argument("--lab", type=Path, required=True)
    frozen.add_argument("--semanteq-root", type=Path, required=True)
    frozen.add_argument("--lean-recheck", type=Path, required=True)
    frozen.add_argument("--out", type=Path, required=True)
    run = commands.add_parser("audit")
    run.add_argument("--repo", type=Path, required=True)
    run.add_argument("--head", required=True)
    run.add_argument("--policy", type=Path, required=True)
    run.add_argument("--review", type=Path)
    run.add_argument("--worker-boundary", required=True,
                     choices=["token-free-ephemeral-worker-v1"])
    run.add_argument("--timeout-ms", type=int, default=900000)
    run.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "freeze":
            freeze(args)
            return 0
        require(1 <= args.timeout_ms <= 3600000, "Invalid process deadline")
        return audit(args)
    except (AuditError, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(json.dumps({"passed": False, "outcome": "non_success", "reason": str(error)}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())

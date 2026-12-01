#!/usr/bin/env python3
"""Audit the committed application lockfile, check dependency pins, and check the update policy."""

import argparse
from copy import deepcopy
from datetime import UTC, datetime, timedelta
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
from urllib.parse import parse_qsl, urlsplit


ROOT = Path(__file__).resolve().parents[1]
POLICY = ".github/ci/dependency-exceptions.json"
DEPENDABOT = ".github/dependabot.yml"
PROTECTION = ".github/ci/branch-protection.json"
DEPENDENCY_WORKFLOW = ".github/workflows/dependencies.yml"
ECOSYSTEMS = {"cargo", "github-actions"}
FORBIDDEN_UPDATES = {"automerge", "auto-merge", "target-branch"}
PROTECTION_FIELDS = {
    "required_status_checks", "enforce_admins", "required_pull_request_reviews", "restrictions",
    "required_linear_history", "allow_force_pushes", "allow_deletions", "block_creations",
    "required_conversation_resolution", "lock_branch", "allow_fork_syncing",
}
MATRIX_TOKEN = re.compile(r"\$\{\{\s*matrix\.(\w+)\s*\}\}")
DATABASE = "https://github.com/RustSec/advisory-db.git"
SCANNER_VERSION = "cargo-audit 0.23.0"
MINIMUM = "1.99.0"
MAX_AGE = timedelta(hours=24)
SHA = re.compile(r"[0-9a-f]{40}")
ADVISORY = re.compile(r"RUSTSEC-\d{4}-\d{4,}", re.ASCII)
PACKAGE = re.compile(r"[A-Za-z0-9_-]+")
VERSION = re.compile(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?")
FIELDS = {"advisory", "package", "version", "owner", "rationale", "mitigation", "review", "expires"}


class GateError(ValueError):
    pass


def run(args, cwd, label, *, env=None, timeout=180, exits=(0,)):
    try:
        result = subprocess.run(args, cwd=cwd, env=env, timeout=timeout, capture_output=True)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise GateError(f"{label} unavailable ({type(error).__name__})") from error
    if result.returncode not in exits:
        raise GateError(f"{label} failed (exit {result.returncode})")
    return result


def utc_time(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z", value):
        raise GateError("expected a UTC timestamp in YYYY-MM-DDTHH:MM:SSZ format")
    return datetime.fromisoformat(value.replace("Z", "+00:00"))


def utc_text(value):
    return value.isoformat(timespec="seconds").replace("+00:00", "Z")


def identity(entry):
    return entry["advisory"], entry["package"], entry["version"]


def exceptions(data):
    if not isinstance(data, dict) or set(data) != {"schema_version", "exceptions"} or type(data["schema_version"]) is not int or data["schema_version"] != 1 or not isinstance(data["exceptions"], list):
        raise GateError("invalid exception policy schema")
    result = {}
    for entry in data["exceptions"]:
        if not isinstance(entry, dict) or set(entry) != FIELDS or not all(isinstance(value, str) and value.strip() and value.isprintable() for value in entry.values()):
            raise GateError("exception needs advisory, package, exact version, owner, rationale, mitigation, review and expiry")
        advisory, package, version = identity(entry)
        if not (ADVISORY.fullmatch(advisory) and PACKAGE.fullmatch(package) and VERSION.fullmatch(version)):
            raise GateError("exception needs an exact advisory, package and version")
        if not re.fullmatch(r"@[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)?", entry["owner"]):
            raise GateError("exception needs a GitHub owner or team handle")
        if not re.fullmatch(r"https://github\.com/[\w.-]+/[\w.-]+/(?:pull|issues)/[1-9][0-9]*(?:#[\w.-]+)?", entry["review"], re.ASCII):
            raise GateError("exception needs a GitHub review link")
        utc_time(entry["expires"])
        key = identity(entry)
        if key in result:
            raise GateError("duplicate exact exception")
        result[key] = entry
    return result


def check_renewals(current, previous):
    for key, entry in current.items():
        old = previous.get(key)
        if old and utc_time(entry["expires"]) > utc_time(old["expires"]) and entry["review"] == old["review"]:
            raise GateError(f"{key[0]}: an expiry extension needs a new review link for {entry['owner']}")


def check_refresh(refresh, now):
    if not isinstance(refresh, dict) or not isinstance(refresh.get("revision"), str) or not SHA.fullmatch(refresh["revision"]):
        raise GateError("missing RustSec refresh evidence")
    fetched = utc_time(refresh.get("refreshed_at"))
    if not timedelta(0) <= now - fetched <= MAX_AGE:
        raise GateError("stale or future RustSec refresh evidence")


def refresh_database(work, now, *, source=DATABASE):
    db = work / "rustsec"
    # A new checkout needs a successful network sync even for an unchanged upstream tip.
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    run(["git", "clone", "--depth", "1", "--single-branch", "--branch", "main", "--no-tags",
         source, str(db)], work, "RustSec upstream refresh", env=env, timeout=120)
    refreshed_at = utc_text(now())
    revision = run(["git", "rev-parse", "HEAD"], db, "RustSec revision", env=env).stdout.decode().strip()
    return db, {"source": source, "revision": revision, "refreshed_at": refreshed_at}


def committed_lock(root):
    locked = run(["git", "show", "HEAD:Cargo.lock"], root, "committed Cargo.lock").stdout
    if not locked or (root / "Cargo.lock").read_bytes() != locked:
        raise GateError("working Cargo.lock differs from the committed lockfile")
    return locked


def audit_findings(scan, lock, refresh, returncode):
    try:
        count = scan["database"]["advisory-count"]
        revision = scan["database"]["last-commit"]
        # With --no-fetch, cargo-audit can report null. Git supplies the exact checkout revision.
        if type(count) is not int or count <= 0 or revision not in (None, refresh["revision"]):
            raise GateError("scanner did not use a nonempty RustSec database at the recorded revision")
        packages = {(p["name"], p["version"], p.get("source")) for p in lock["package"]}
        if scan["lockfile"]["dependency-count"] != len(lock["package"]):
            raise GateError("scanner package count does not match Cargo.lock")
        settings = scan["settings"]
        if (any(settings[key] != [] for key in ("ignore", "target_arch", "target_os"))
                or settings["severity"] is not None
                or set(settings["informational_warnings"]) != {"notice", "unsound", "unmaintained"}):
            raise GateError("scanner used unexpected advisory filters")
        vuln = scan["vulnerabilities"]
        entries = vuln["list"]
        if (not isinstance(entries, list) or vuln["found"] is not bool(entries)
                or vuln["count"] != len(entries) or returncode != int(bool(entries))):
            raise GateError("scanner status disagrees with its advisory report")
        warnings = scan["warnings"]
        if not isinstance(warnings, dict) or any(
            kind not in {"notice", "unsound", "unmaintained"} or not isinstance(rows, list)
            for kind, rows in warnings.items()
        ):
            raise GateError("scanner returned unsupported warning data")
        findings = []
        groups = [("vulnerability", entries), *warnings.items()]
        for kind, rows in groups:
            for row in rows:
                advisory, pkg = row["advisory"], row["package"]
                name, version, source = pkg["name"], pkg["version"], pkg["source"]
                if (not ADVISORY.fullmatch(advisory["id"]) or advisory["package"] != name
                        or (name, version, source) not in packages):
                    raise GateError("scanner advisory does not identify a package in the committed lockfile")
                findings.append({"advisory": advisory["id"], "package": name, "version": version, "kind": kind})
    except (AttributeError, KeyError, TypeError) as error:
        raise GateError("invalid scanner report") from error
    return sorted(findings, key=identity)


def apply_policy(findings, policy, now):
    results = []
    for finding in findings:
        key = identity(finding)
        result = {**finding, "disposition": "unexcepted"}
        entry = policy.get(key)
        if entry:
            result.update(owner=entry["owner"], review=entry["review"], expires=entry["expires"])
            result["disposition"] = "excepted" if now < utc_time(entry["expires"]) else "expired"
        else:
            owners = sorted({entry["owner"] for match, entry in policy.items() if match[:2] == key[:2]})
            if owners:
                result["other_version_owners"] = owners
        results.append(result)
    return results


def evaluate_scan(scan, lock, refresh, returncode, policy, now):
    check_refresh(refresh, now)
    findings = apply_policy(audit_findings(scan, lock, refresh, returncode), policy, now)
    if any(finding["disposition"] != "excepted" for finding in findings):
        return "blocked", findings
    return ("excepted" if findings else "clean"), findings


def previous_policy(root):
    # actions/checkout uses the PR merge commit. Its first parent is the base.
    paths = run(["git", "ls-tree", "--name-only", "HEAD^1", "--", POLICY], root, "base exception policy").stdout
    if not paths:
        return {}
    return exceptions(json.loads(run(["git", "show", f"HEAD^1:{POLICY}"], root, "base exception policy").stdout))


def check_locked_metadata(root, locked):
    run(["cargo", f"+{MINIMUM}", "metadata", "--locked", "--format-version", "1"], root,
        "cargo metadata --locked", timeout=300)
    if committed_lock(root) != locked:
        raise GateError("Cargo metadata changed the scanned lockfile")


def scan_lockfile(root, scanner, *, pull_request=False, now=lambda: datetime.now(UTC)):
    report = {"schema_version": 1, "scanner_version": None, "lock_sha256": None,
              "coverage": "RustSec advisories for crates.io packages in the root Cargo.lock",
              "database": None, "status": "unavailable", "findings": None}
    stage = "lockfile"
    try:
        locked = committed_lock(root)
        report["lock_sha256"] = hashlib.sha256(locked).hexdigest()
        stage = "exception policy"
        policy = exceptions(json.loads((root / POLICY).read_bytes()))
        if pull_request:
            check_renewals(policy, previous_policy(root))
        stage = "RustSec refresh"
        with tempfile.TemporaryDirectory(prefix="dependency-audit-") as tmp:
            work = Path(tmp)
            db, report["database"] = refresh_database(work, now)
            check_refresh(report["database"], now())
            stage = "locked Cargo metadata"
            check_locked_metadata(root, locked)
            stage = "cargo-audit"
            # Neither project nor user audit.toml may suppress findings.
            home = work / "cargo-home"
            home.mkdir()
            env = dict(os.environ, CARGO_HOME=str(home), HOME=str(work), USERPROFILE=str(work))
            version = run([scanner, "--version"], work, "scanner version", env=env).stdout.decode().strip()
            if version != SCANNER_VERSION:
                raise GateError(f"expected {SCANNER_VERSION}")
            report["scanner_version"] = version
            lock_copy = work / "Cargo.lock"
            lock_copy.write_bytes(locked)
            result = run([scanner, "audit", "--json", "--no-fetch", "--no-yanked", "--db", str(db),
                          "--file", str(lock_copy)], work, "cargo-audit scan", env=env, exits=(0, 1))
            stage = "scan evaluation"
            evaluated = now()
            report["evaluated_at"] = utc_text(evaluated)
            report["status"], report["findings"] = evaluate_scan(
                json.loads(result.stdout), tomllib.loads(locked.decode()), report["database"],
                result.returncode, policy, evaluated,
            )
    except (OSError, ValueError) as error:
        report.update(status="unavailable", findings=None)
        report["stage"] = stage
        # Include only gate diagnostics, not scanner output or advisory descriptions.
        report["error"] = str(error) if isinstance(error, GateError) else f"invalid or unavailable {stage} data ({type(error).__name__})"
    return report


def check_git_pins(lock):
    for package in [*lock["package"], *lock.get("patch", {}).get("unused", [])]:
        source = package.get("source", "")
        if source.startswith("git+"):
            url = urlsplit(source[4:])
            if not SHA.fullmatch(url.fragment) or parse_qsl(url.query, keep_blank_values=True) != [("rev", url.fragment)]:
                raise GateError(f"{package['name']}: Git dependency needs a full rev that matches Cargo.lock")


def check_action_ref(step, path):
    if "uses" not in step:
        return
    ref = step["uses"]
    if isinstance(ref, str) and ref.startswith("./"):
        return
    action, at, revision = ref.rpartition("@") if isinstance(ref, str) else ("", "", "")
    if (not at or not re.fullmatch(r"[\w.-]+/[\w.-]+(?:/[\w.-]+)*", action, re.ASCII)
            or not SHA.fullmatch(revision)):
        raise GateError(f"{path}: external action or reusable workflow needs a full commit SHA: {ref}")
    if action.lower() == "actions/checkout" and step.get("with", {}).get("persist-credentials", "").lower() != "false":
        raise GateError(f"{path}: checkout must not persist credentials")


def check_pins(root):
    import yaml  # Only the static pin check needs PyYAML.

    check_git_pins(tomllib.loads(committed_lock(root).decode()))
    paths = run(["git", "ls-files", "-z", "--", ".github/workflows/*.yml", ".github/workflows/*.yaml",
                 ":(glob)**/action.yml", ":(glob)**/action.yaml"], root, "GitHub Actions inventory").stdout
    errors = []
    for path in filter(None, paths.decode().split("\0")):
        try:
            # Parse scalars as strings so the YAML 1.1 aliases "no" and "off" are not false.
            document = yaml.load((root / path).read_text(), Loader=yaml.BaseLoader)
            if Path(path).parent == Path(".github/workflows"):
                for job in document["jobs"].values():
                    check_action_ref(job, path)
                    for step in job.get("steps", []):
                        check_action_ref(step, path)
            else:
                for step in document["runs"].get("steps", []):
                    check_action_ref(step, path)
        except (AttributeError, KeyError, OSError, TypeError, ValueError, yaml.YAMLError) as error:
            errors.append(f"{path}: {error}" if not isinstance(error, GateError) else str(error))
    if errors:
        raise GateError("\n".join(errors))


def required_checks(root):
    """Return the check names of every dependency workflow job."""
    import yaml

    document = yaml.load((root / DEPENDENCY_WORKFLOW).read_text(), Loader=yaml.BaseLoader)
    names = []
    for job_name, job in document["jobs"].items():
        label = job.get("name")
        if not isinstance(label, str) or not label.strip():
            raise GateError(f"{job_name}: the job needs a stable name for a required check")
        keys = set(MATRIX_TOKEN.findall(label))
        if not keys:
            names.append(label)
            continue
        if len(keys) != 1:
            raise GateError(f"{job_name}: the check name uses more than one matrix value")
        key = keys.pop()
        values = job.get("strategy", {}).get("matrix", {}).get(key)
        if not isinstance(values, list) or not values:
            raise GateError(f"{job_name}: the check name needs a matrix list for {key}")
        names.extend(MATRIX_TOKEN.sub(lambda match, value=value: value, label) for value in values)
    return sorted(names)


def check_dependabot(document):
    if not isinstance(document, dict) or set(document) != {"version", "updates"}:
        raise GateError("Dependabot config needs version and updates only")
    if document["version"] != "2" or not isinstance(document["updates"], list):
        raise GateError("Dependabot config needs version 2 and an updates list")
    seen = set()
    for entry in document["updates"]:
        ecosystem = entry.get("package-ecosystem")
        if ecosystem not in ECOSYSTEMS:
            raise GateError(f"Unsupported update ecosystem: {ecosystem}")
        if ecosystem in seen:
            raise GateError(f"Duplicate update entry: {ecosystem}")
        seen.add(ecosystem)
        if entry.get("directory") != "/":
            raise GateError(f"{ecosystem}: updates need the repository root")
        schedule = entry.get("schedule")
        if not isinstance(schedule, dict) or schedule.get("interval") != "weekly":
            raise GateError(f"{ecosystem}: updates must run weekly")
        if not re.fullmatch(r"[1-9][0-9]*", str(entry.get("open-pull-requests-limit", ""))):
            raise GateError(f"{ecosystem}: updates need a positive pull request limit")
        forbidden = FORBIDDEN_UPDATES & set(entry)
        if forbidden:
            raise GateError(f"{ecosystem}: updates must not set {sorted(forbidden)}")
        execution = entry.get("insecure-external-code-execution")
        if execution not in (None, "deny"):
            raise GateError(f"{ecosystem}: updates must deny external code execution")
    if seen != ECOSYSTEMS:
        raise GateError("Dependabot must update cargo and github-actions")


def check_protection(policy, checks):
    if set(policy) != {"branch", "repository", "branch_protection", "apply"}:
        raise GateError("Branch protection policy needs branch, repository, branch_protection and apply")
    if policy["branch"] != "main":
        raise GateError("Branch protection policy must name the main branch")
    apply = policy["apply"]
    if (not isinstance(apply, list) or len(apply) != 2
            or not all(isinstance(line, str) and line.strip() for line in apply)):
        raise GateError("Branch protection policy needs the two apply commands")
    repository = policy["repository"]
    if repository.get("allow_auto_merge") is not False:
        raise GateError("The repository must disable auto-merge")
    protection = policy["branch_protection"]
    unknown = set(protection) - PROTECTION_FIELDS
    if unknown:
        raise GateError(f"Unknown branch protection fields: {sorted(unknown)}")
    missing = PROTECTION_FIELDS - set(protection)
    if missing:
        raise GateError(f"Missing branch protection fields: {sorted(missing)}")
    status = protection["required_status_checks"]
    if status.get("strict") is not True:
        raise GateError("Required checks must pass on the current base")
    if sorted(status.get("contexts") or []) != checks:
        raise GateError("Required checks must name every dependency job and no other check")
    reviews = protection["required_pull_request_reviews"]
    count = reviews.get("required_approving_review_count")
    if type(count) is not int or count < 1:
        raise GateError("A dependency change needs one approving review")
    for field in ("dismiss_stale_reviews", "require_last_push_approval"):
        if reviews.get(field) is not True:
            raise GateError(f"Required review setting must be true: {field}")
    allowances = reviews.get("bypass_pull_request_allowances")
    if not isinstance(allowances, dict) or set(allowances) != {"users", "teams", "apps"}:
        raise GateError("Bypass allowances need users, teams and apps lists")
    if any(allowances[kind] for kind in ("users", "teams", "apps")):
        raise GateError("No user, team, or app may bypass review")
    if protection["enforce_admins"] is not True:
        raise GateError("Admins must not bypass branch protection")
    for field in ("allow_force_pushes", "allow_deletions", "block_creations",
                  "lock_branch", "allow_fork_syncing"):
        if protection[field] is not False:
            raise GateError(f"Branch protection field must be false: {field}")
    for field in ("required_linear_history", "required_conversation_resolution"):
        if protection[field] is not True:
            raise GateError(f"Branch protection field must be true: {field}")
    if protection["restrictions"] is not None:
        raise GateError("The push restriction list must stay empty")


def load_update_policy(root):
    import yaml

    dependabot = yaml.load((root / DEPENDABOT).read_text(), Loader=yaml.BaseLoader)
    return dependabot, json.loads((root / PROTECTION).read_text())


def check_update_policy(root=ROOT):
    dependabot, protection = load_update_policy(root)
    checks = required_checks(root)
    check_dependabot(dependabot)
    check_protection(protection, checks)
    return checks


def update_policy_controls(root=ROOT):
    dependabot, protection = load_update_policy(root)
    checks = required_checks(root)
    check_dependabot(dependabot)
    check_protection(protection, checks)

    def refusals(check, document, cases):
        for label, change in cases:
            variant = deepcopy(document)
            change(variant)
            try:
                check(variant)
            except GateError as error:
                print(f"Accepted refusal: {label}: {error}")
            else:
                raise GateError(f"missing refusal: {label}")

    refusals(check_dependabot, dependabot, [
        ("one ecosystem", lambda data: data["updates"].pop()),
        ("daily schedule", lambda data: data["updates"][0]["schedule"].update(interval="daily")),
        ("unattended merge", lambda data: data["updates"][0].update(automerge="true")),
        ("external code execution",
         lambda data: data["updates"][0].update({"insecure-external-code-execution": "allow"})),
    ])
    refusals(lambda data: check_protection(data, checks), protection, [
        ("no approval", lambda data: data["branch_protection"]["required_pull_request_reviews"]
         .update(required_approving_review_count=0)),
        ("stale approval", lambda data: data["branch_protection"]["required_pull_request_reviews"]
         .update(dismiss_stale_reviews=False)),
        ("app bypass", lambda data: data["branch_protection"]["required_pull_request_reviews"]
         ["bypass_pull_request_allowances"].update(apps=["dependabot"])),
        ("admin bypass", lambda data: data["branch_protection"].update(enforce_admins=False)),
        ("auto merge", lambda data: data["repository"].update(allow_auto_merge=True)),
        ("missing check", lambda data: data["branch_protection"]["required_status_checks"]
         ["contexts"].pop()),
    ])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    audit = commands.add_parser("audit")
    audit.add_argument("--scanner", type=Path, required=True)
    audit.add_argument("--report", type=Path, required=True)
    audit.add_argument("--pull-request", action="store_true")
    commands.add_parser("pins")
    policy = commands.add_parser("policy")
    policy.add_argument("--controls", action="store_true")
    args = parser.parse_args()
    try:
        if args.command == "pins":
            check_pins(ROOT)
            print("Cargo and GitHub Actions pins pass")
            return 0
        if args.command == "policy":
            checks = check_update_policy(ROOT)
            if args.controls:
                update_policy_controls(ROOT)
            print(f"Dependency update policy passes: {len(checks)} required checks")
            return 0
        report = scan_lockfile(ROOT, str(args.scanner.absolute()), pull_request=args.pull_request)
        args.report.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
        print(json.dumps(report, sort_keys=True))
        return 0 if report["status"] in {"clean", "excepted"} else 1
    except (ImportError, OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())

"""Check the specification audit boundary and the real optional proof path."""

import argparse
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
EXTENSION = ROOT / "extensions/specification_audit_ci"
sys.path.insert(0, str(EXTENSION))
import audit
import fixture

CATALOG = audit.load(ROOT / "tests/fixtures/statement-audit/manifest.json")


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.value = {"schema": 1, "profile": audit.PROFILE, "base_revision": "self", "obligations": [{
            "id": "result", "base_id": "result", "path": "Result.lean", "declaration": "reference",
            "contract": "contract.json", "harness": "harness.json", "claim": "equivalent",
            "fixture": "logical-rearrangement",
        }]}

    def test_supported_manifest(self):
        self.assertEqual(set(audit.manifest(self.value)), {"result"})

    def test_missing_and_duplicate_obligations(self):
        for rows in [[], self.value["obligations"] * 2]:
            with self.subTest(rows=rows), self.assertRaises(audit.AuditError):
                audit.manifest(dict(self.value, obligations=rows))

    def test_profile_and_policy_fields_cannot_change(self):
        for value in [dict(self.value, profile="lean-4.33"), dict(self.value, disabled=True),
                      dict(self.value, schema=True)]:
            with self.subTest(value=value), self.assertRaises(audit.AuditError):
                audit.manifest(value)

    def test_missing_inventory_entry(self):
        rows = audit.manifest(self.value)
        for entries in [{}, {"Result.lean": None, "Hidden.lean": None}]:
            with self.subTest(entries=entries), self.assertRaises(audit.AuditError):
                audit.inventory(entries, rows)

    def test_unsafe_paths(self):
        for path in ["../policy.json", "/tmp/policy", "x/../y", "x\\y", "./x", "x//y", ""]:
            with self.subTest(path=path), self.assertRaises(audit.AuditError):
                audit.safe_path(path)

    def test_duplicate_json_fields(self):
        with self.assertRaises(audit.AuditError):
            audit.decode('{"schema":1,"schema":2}')

    def test_environment_has_no_credentials(self):
        with mock.patch.dict(os.environ, {"GITHUB_TOKEN": "secret", "AWS_SECRET_ACCESS_KEY": "secret"}):
            clean = audit.environment("/tmp/home")
        self.assertNotIn("GITHUB_TOKEN", clean)
        self.assertNotIn("AWS_SECRET_ACCESS_KEY", clean)
        self.assertNotIn("LEAN_PATH", clean)
        self.assertNotIn("SEMANTEQ_NO_PROOFAUDIT", clean)
        self.assertNotIn("COMPILER_LAB_LEAN_RECHECK", clean)

    def test_recheck_profiles_need_an_exact_trusted_identity(self):
        with tempfile.TemporaryDirectory() as temp:
            profiles = Path(temp) / "profiles.json"
            audit.save(profiles, {"schema": 2, "profiles": {audit.LEAN: {}}})
            frozen = {"path": str(profiles), "sha256": audit.file_sha(profiles)}
            self.assertEqual(audit.file_sha(profiles), frozen["sha256"])
            self.assertEqual(audit.environment("/tmp/home", profiles)["COMPILER_LAB_LEAN_RECHECK"],
                             str(profiles))
            audit.save(profiles, {"schema": 2, "profiles": {audit.LEAN: {"lean": {}}}})
            self.assertNotEqual(audit.file_sha(profiles), frozen["sha256"])

    def test_zero_exit_does_not_replace_structured_success(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for state in ["refusal", "inconclusive", "unsupported", "unavailable", "timeout", "harness_error"]:
                audit.save(root / "report.json", {"schema": 1, "kind": "statement_audit", "passed": False,
                                                   "statement_audit": state})
                with self.subTest(state=state), self.assertRaises(audit.AuditError):
                    audit.validate_audit(root, "logical-rearrangement", {}, "reference", "candidate", 0)

    def test_extra_assumptions_change_the_exact_source(self):
        pair = audit.check_catalog(CATALOG)["logical-rearrangement"]
        candidate = audit.source(pair, "candidate")
        for suffix in [b"\naxiom extra : False\n", b"\nimport Mathlib\n", b"\n#eval IO.println 1\n"]:
            self.assertNotEqual(candidate, candidate + suffix)


class GitBoundaryTests(unittest.TestCase):
    def test_real_local_pull_request_has_distinct_source_commits(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "fixture"
            repo, base, head = fixture.create(root, CATALOG)
            self.assertNotEqual(base, head)
            self.assertEqual(fixture.command(repo, "rev-parse", "refs/pull/1/head"), head)
            event = audit.load(root / "pull-request.json")
            self.assertTrue(event["local_only"])
            self.assertIn("Result.lean", event["changed_paths"])
            pair = audit.check_catalog(CATALOG)["logical-rearrangement"]
            self.assertEqual(audit.blob(repo, audit.tree(repo, base), "Result.lean"), audit.source(pair, "reference"))
            self.assertEqual(audit.blob(repo, audit.tree(repo, head), "Result.lean"), audit.source(pair, "candidate"))

    def test_trusted_files_cannot_be_in_candidate_repository(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp).resolve()
            with self.assertRaises(audit.AuditError):
                audit.outside(repo / "policy.json", repo)

    def test_branch_name_is_not_an_immutable_revision(self):
        with self.assertRaises(audit.AuditError):
            audit.revision(Path("."), "HEAD")


@unittest.skipUnless(os.environ.get("COMPILER_LAB_REAL_SPECIFICATION_AUDIT") == "1",
                     "Set COMPILER_LAB_REAL_SPECIFICATION_AUDIT=1 for the real pinned proof path")
class RealAuditorTests(unittest.TestCase):
    def prepare(self, root, name="logical-rearrangement"):
        repo, base, head = fixture.create(root, CATALOG, name)
        args = argparse.Namespace(repo=repo, base=base, manifest=".spec-audit.json",
                                  catalog=ROOT / "tests/fixtures/statement-audit/manifest.json",
                                  driver=ROOT / "src/validation/statement_audit/Audit.lean",
                                  lab=Path(os.environ.get("COMPILER_LAB", ROOT / "target/debug/compiler-lab")),
                                  semanteq_root=Path(os.environ.get("SEMANTEQ_ROOT", ROOT / ".tools/semanteq")),
                                  lean_recheck=Path(os.environ.get("LEAN_RECHECK_PROFILES",
                                                                  ROOT / ".tools/lean-recheck/profiles.json")),
                                  out=root / "trusted")
        audit.freeze(args)
        run = argparse.Namespace(repo=repo, head=head, policy=args.out / "policy.json", review=None,
                                 worker_boundary="token-free-ephemeral-worker-v1", timeout_ms=900000,
                                 out=root / "evidence")
        return run

    def commit(self, args):
        fixture.command(args.repo, "add", ".")
        fixture.command(args.repo, "commit", "-m", "Change the candidate audit input")
        args.head = fixture.command(args.repo, "rev-parse", "HEAD")

    def test_supported_equivalent_reformulation(self):
        with tempfile.TemporaryDirectory() as temp:
            args = self.prepare(Path(temp) / "positive")
            self.assertEqual(audit.audit(args), 0)
            result = audit.load(args.out / "result.json")
            self.assertTrue(result["equivalence"])
            self.assertEqual(len(result["obligations"][0]["evidence"]["elaborated"]), 2)

    def test_real_negative_audits(self):
        for name in ["dropped-postconditions", "strengthened-preconditions", "extra-assumption", "dead-reference-mention"]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as temp:
                args = self.prepare(Path(temp) / "negative", name)
                self.assertEqual(audit.audit(args), 2)
                result = audit.load(args.out / "result.json")
                self.assertFalse(result["equivalence"])
                self.assertEqual(result["obligations"][0]["outcome"], "non_success")
                self.assertTrue((args.out / "audit-0000/report.json").is_file())
                if name == "dead-reference-mention":
                    processes = list((args.out / "audit-0000/commands").glob("*/process.json"))
                    self.assertEqual(len(processes), 1)
                    process = audit.load(processes[0])
                    self.assertEqual(process["status"], "success")
                    self.assertEqual(process["exit_code"], 0)

    def test_real_timeout_is_not_success(self):
        with tempfile.TemporaryDirectory() as temp:
            args = self.prepare(Path(temp) / "timeout")
            args.timeout_ms = 1
            self.assertEqual(audit.audit(args), 2)
            self.assertFalse(audit.load(args.out / "result.json")["passed"])

    def test_changed_source_and_stale_map_cannot_pass(self):
        for mode in ["extra", "stale", "missing", "profile"]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                args = self.prepare(Path(temp) / "changed")
                manifest = audit.load(args.repo / ".spec-audit.json")
                if mode == "extra":
                    with (args.repo / "Result.lean").open("a") as stream:
                        stream.write("\naxiom injected : False\n")
                elif mode == "stale":
                    manifest["base_revision"] = "0" * 40
                elif mode == "missing":
                    manifest["obligations"] = []
                else:
                    manifest["profile"] = "lean-4.33"
                audit.save(args.repo / ".spec-audit.json", manifest)
                self.commit(args)
                if mode == "extra":
                    self.assertEqual(audit.audit(args), 2)
                else:
                    with self.assertRaises(audit.AuditError):
                        audit.audit(args)

    def test_added_removed_and_renamed_obligations_need_review(self):
        for mode in ["renamed", "added-and-removed"]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                args = self.prepare(Path(temp) / "inventory")
                candidate = audit.load(args.repo / ".spec-audit.json")
                row = candidate["obligations"][0]
                row["id"] = "contract.new-result"
                row["claim"] = "intentional"
                if mode == "added-and-removed":
                    row["base_id"] = "contract.absent"
                audit.save(args.repo / ".spec-audit.json", candidate)
                self.commit(args)
                self.assertEqual(audit.audit(args), 2)
                result = audit.load(args.out / "result.json")
                changes = {item["change"] for item in result["obligations"]}
                self.assertEqual(changes, {"renamed"} if mode == "renamed" else {"added", "removed"})
                self.assertTrue(all(item["outcome"] == "review_required" for item in result["obligations"]))

    def test_stale_reference_and_missing_checker_are_non_success(self):
        for mode in ["stale-reference", "missing-checker"]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                args = self.prepare(Path(temp) / "trusted-input")
                policy = audit.load(args.policy)
                if mode == "stale-reference":
                    policy["obligations"]["contract.result"]["files"]["path"]["sha256"] = "0" * 64
                else:
                    policy["checker"]["path"] = str(args.policy.parent / "missing-checker")
                audit.save(args.policy, policy)
                with self.assertRaises((audit.AuditError, OSError)):
                    audit.audit(args)

    def test_intentional_review_never_becomes_equivalence(self):
        with tempfile.TemporaryDirectory() as temp:
            args = self.prepare(Path(temp) / "intentional")
            candidate = audit.load(args.repo / ".spec-audit.json")
            candidate["obligations"][0]["claim"] = "intentional"
            audit.save(args.repo / ".spec-audit.json", candidate)
            self.commit(args)
            review = args.out.parent / "review.json"
            audit.save(review, {"schema": 1, "policy_sha256": audit.file_sha(args.policy),
                                "head_revision": args.head, "map_sha256": audit.file_sha(args.repo / ".spec-audit.json"),
                                "reviewer": "local test reviewer", "decisions": [{
                                    "id": "contract.result", "change": "intentional", "decision": "approve",
                                    "reason": "The separate semantic review approves this change"}]})
            args.review = review
            self.assertEqual(audit.audit(args), 2)
            self.assertFalse(audit.load(args.out / "result.json")["equivalence"])


if __name__ == "__main__":
    unittest.main()

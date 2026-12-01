import importlib.util
from datetime import UTC, datetime, timedelta
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "nix" / "check-dependency-advisories.py"
SPEC = importlib.util.spec_from_file_location("dependency_advisories", SCRIPT)
GATE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GATE)
NOW = datetime(2026, 1, 1, tzinfo=UTC)
REV = "1" * 40
SOURCE = "registry+https://github.com/rust-lang/crates.io-index"
PACKAGE = {"name": "synthetic-transitive", "version": "1.2.3", "source": SOURCE}
LOCK = {"package": [
    {"name": "root", "version": "0.1.0", "dependencies": ["parent"]},
    {"name": "parent", "version": "0.1.0", "dependencies": [PACKAGE["name"]]},
    PACKAGE,
]}
ENTRY = {
    "advisory": "RUSTSEC-0000-0001",
    "package": PACKAGE["name"],
    "version": PACKAGE["version"],
    "owner": "@test-team",
    "rationale": "Test control",
    "mitigation": "Test control",
    "review": "https://github.com/example/project/pull/1",
    "expires": GATE.utc_text(NOW),
}


def refresh(when=NOW):
    return {"revision": REV, "refreshed_at": GATE.utc_text(when)}


def scanner_report(*ids):
    rows = [{"advisory": {"id": item, "package": PACKAGE["name"], "description": "Do not emit"},
             "package": PACKAGE} for item in ids]
    return {
        "database": {"advisory-count": 7, "last-commit": None},
        "lockfile": {"dependency-count": len(LOCK["package"])},
        "settings": {"ignore": [], "target_arch": [], "target_os": [], "severity": None,
                     "informational_warnings": ["notice", "unsound", "unmaintained"]},
        "vulnerabilities": {"count": len(rows), "list": rows, "found": bool(rows)},
        "warnings": {},
    }


def policy(*entries):
    return GATE.exceptions({"schema_version": 1, "exceptions": list(entries)})


def git(root, *args):
    return subprocess.check_output(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
         "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
        cwd=root, stderr=subprocess.PIPE,
    )


class AdvisoryControls(unittest.TestCase):
    def test_fresh_no_findings(self):
        self.assertEqual(GATE.evaluate_scan(scanner_report(), LOCK, refresh(), 0, {}, NOW), ("clean", []))
        GATE.check_refresh(refresh(NOW - timedelta(hours=24)), NOW)

    def test_stale_missing_or_future_refresh_is_not_clean(self):
        for evidence in (None, refresh(NOW - timedelta(hours=24, seconds=1)), refresh(NOW + timedelta(seconds=1))):
            with self.subTest(evidence=evidence), self.assertRaises(GATE.GateError):
                GATE.evaluate_scan(scanner_report(), LOCK, evidence, 0, {}, NOW)

    def test_empty_database_wrong_revision_or_bad_exit_is_not_clean(self):
        controls = [
            ({"database": {"advisory-count": 0, "last-commit": None}}, 0),
            ({"database": {"advisory-count": 5, "last-commit": "2" * 40}}, 0),
            ({"settings": {**scanner_report()["settings"], "ignore": [ENTRY["advisory"]]}}, 0),
            ({}, 1),
        ]
        for patch, exit_code in controls:
            with self.subTest(patch=patch, exit_code=exit_code), self.assertRaises(GATE.GateError):
                GATE.evaluate_scan({**scanner_report(), **patch}, LOCK, refresh(), exit_code, {}, NOW)

    def test_exact_exception_expires_at_utc_boundary(self):
        scan = scanner_report(ENTRY["advisory"])
        before = NOW - timedelta(seconds=1)
        status, rows = GATE.evaluate_scan(scan, LOCK, refresh(before), 1, policy(ENTRY), before)
        self.assertEqual(status, "excepted")
        self.assertEqual(rows[0]["review"], ENTRY["review"])
        self.assertNotIn("description", rows[0])
        status, rows = GATE.evaluate_scan(scan, LOCK, refresh(), 1, policy(ENTRY), NOW)
        self.assertEqual(status, "blocked")
        self.assertEqual(rows[0]["disposition"], "expired")
        self.assertEqual(rows[0]["owner"], ENTRY["owner"])

    def test_other_version_or_advisory_is_not_excepted(self):
        later = GATE.utc_text(NOW + timedelta(days=1))
        scan = scanner_report(ENTRY["advisory"], "RUSTSEC-0000-0002")
        status, rows = GATE.evaluate_scan(scan, LOCK, refresh(), 1, policy({**ENTRY, "expires": later}), NOW)
        self.assertEqual(status, "blocked")
        self.assertEqual([row["disposition"] for row in rows], ["excepted", "unexcepted"])
        status, rows = GATE.evaluate_scan(scan, LOCK, refresh(), 1,
                                          policy({**ENTRY, "version": "1.2.4", "expires": later}), NOW)
        self.assertEqual(status, "blocked")
        self.assertEqual(rows[0]["other_version_owners"], [ENTRY["owner"]])

    def test_exception_rejects_wildcards_and_silent_expiry_extension(self):
        for version in ("1.*", ">=1.2.3", "1.2", "=1.2.3"):
            with self.subTest(version=version), self.assertRaises(GATE.GateError):
                policy({**ENTRY, "version": version})
        extended = {**ENTRY, "expires": GATE.utc_text(NOW + timedelta(days=1))}
        with self.assertRaisesRegex(GATE.GateError, "new review link"):
            GATE.check_renewals(policy(extended), policy(ENTRY))
        GATE.check_renewals(policy({**extended, "review": "https://github.com/example/project/pull/2"}), policy(ENTRY))

    def test_informational_advisory_is_not_silently_accepted(self):
        finding = scanner_report(ENTRY["advisory"])["vulnerabilities"]["list"][0]
        scan = {**scanner_report(), "warnings": {"unsound": [finding]}}
        status, rows = GATE.evaluate_scan(scan, LOCK, refresh(), 0, {}, NOW)
        self.assertEqual(status, "blocked")
        self.assertEqual(rows[0]["kind"], "unsound")

    def test_fresh_sync_even_if_upstream_revision_does_not_change(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            upstream = root / "upstream"
            upstream.mkdir()
            git(upstream, "init", "-b", "main")
            git(upstream, "commit", "--allow-empty", "-m", "advisory data")
            observations = []
            for index in range(2):
                work = root / str(index)
                work.mkdir()
                when = NOW + timedelta(seconds=index)
                _, evidence = GATE.refresh_database(work, lambda: when, source=upstream.as_uri())
                observations.append(evidence)
            self.assertEqual(observations[0]["revision"], observations[1]["revision"])
            self.assertNotEqual(observations[0]["refreshed_at"], observations[1]["refreshed_at"])
            failed = root / "failed"
            failed.mkdir()
            with self.assertRaisesRegex(GATE.GateError, "upstream refresh failed"):
                GATE.refresh_database(failed, lambda: NOW, source=(root / "absent").as_uri())

    def test_worktree_lock_drift_is_reported_as_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git(root, "init")
            lock = root / "Cargo.lock"
            lock.write_text("version = 4\n")
            git(root, "add", "Cargo.lock")
            git(root, "commit", "-m", "lock")
            lock.write_text("version = 4\n# not committed\n")
            report = GATE.scan_lockfile(root, "not-needed")
            self.assertEqual(report["status"], "unavailable")
            self.assertIsNone(report["findings"])
            self.assertIn("differs", report["error"])

    def test_manifest_update_requires_a_matching_committed_lock(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git(root, "init")
            (root / "src").mkdir()
            (root / "src/lib.rs").touch()
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2024"\n')
            subprocess.run(["cargo", f"+{GATE.MINIMUM}", "generate-lockfile", "--offline"], cwd=root,
                           check=True, capture_output=True, timeout=30)
            git(root, "add", "Cargo.lock", "Cargo.toml", "src/lib.rs")
            git(root, "commit", "-m", "locked project")
            locked = GATE.committed_lock(root)
            GATE.check_locked_metadata(root, locked)
            manifest.write_text(manifest.read_text().replace('"0.1.0"', '"0.2.0"'))
            git(root, "add", "Cargo.toml")
            git(root, "commit", "-m", "manifest without lock update")
            with self.assertRaisesRegex(GATE.GateError, "cargo metadata --locked failed"):
                GATE.check_locked_metadata(root, locked)
            self.assertEqual(GATE.committed_lock(root), locked)


class PinControls(unittest.TestCase):
    def test_cargo_proposal_requires_matching_full_git_revision(self):
        upstream = "git+https://github.com/example/library"
        GATE.check_git_pins({"package": [{"name": "git-dep", "source": f"{upstream}?rev={REV}#{REV}"}]})
        for query in ("branch=main", "tag=v1", "rev=1111111", f"rev={'2' * 40}", f"rev={REV}&branch=main"):
            with self.subTest(query=query), self.assertRaisesRegex(GATE.GateError, "full rev"):
                GATE.check_git_pins({"package": [{"name": "git-dep", "source": f"{upstream}?{query}#{REV}"}]})

    def test_actions_proposal_requires_full_pin_and_no_checkout_credentials(self):
        path = ".github/workflows/sample.yml"
        checkout = {"uses": f"actions/checkout@{REV}", "with": {"persist-credentials": "false"}}
        GATE.check_action_ref(checkout, path)
        GATE.check_action_ref({"uses": f"org/repo/.github/workflows/test.yml@{REV}"}, path)
        for revision in ("v4", "main", REV[:7]):
            with self.subTest(revision=revision), self.assertRaisesRegex(GATE.GateError, "full commit SHA"):
                GATE.check_action_ref({**checkout, "uses": f"actions/checkout@{revision}"}, path)
        for value in ({}, {"persist-credentials": "no"}, {"persist-credentials": "true"}):
            with self.subTest(value=value), self.assertRaisesRegex(GATE.GateError, "persist credentials"):
                GATE.check_action_ref({**checkout, "with": value}, path)


if __name__ == "__main__":
    unittest.main()

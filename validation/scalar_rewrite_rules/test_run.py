import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


HERE = Path(__file__).resolve().parent
ACCEPTED = HERE / "accepted.lean"
TOOLCHAIN = "leanprover/lean4:v4.33.1"
PROFILES = HERE.parents[1] / ".tools/lean-recheck/profiles.json"
ARCHIVE = os.environ.get("SCALAR_RULE_LEAN_ARCHIVE")
SIGNATURE = "(x y : BitVec 64) :"
PROP = "∀ (x y : BitVec 64), (x ^^^ y) ^^^ y = x"


class GateHarness(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def run_gate(self, name, candidate=ACCEPTED, profiles=None, observation="final-word"):
        profiles = profiles or self.root / "absent-profiles.json"
        out = self.root / name
        proc = subprocess.run([
            sys.executable, str(HERE / "run.py"), str(candidate), "--out", str(out),
            "--profiles", str(profiles), "--archive", ARCHIVE or str(self.root / "absent.zip"),
            "--observation", observation,
        ], capture_output=True, text=True, timeout=900)
        receipt_path = out / "receipt.json"
        self.assertTrue(receipt_path.is_file(), proc.stdout + proc.stderr)
        return proc, json.loads(receipt_path.read_text())

    def assert_gate(self, proc, receipt, *, status, reason=None):
        expected = {"accepted": 0, "rejected": 1, "absent": 2}[status]
        self.assertEqual(proc.returncode, expected, (proc.stdout, proc.stderr, receipt))
        self.assertEqual(receipt["status"], status)
        self.assertEqual(receipt["accepted"], status == "accepted")
        self.assertEqual(receipt["kind"], "source-scalar-rule-proof")
        self.assertEqual(receipt["observation"], "final-word")
        if reason is not None:
            self.assertEqual(receipt["reason"], reason)


class AdmissionCase(GateHarness):
    def test_step_checksum_refused_without_checkers(self):
        proc, receipt = self.run_gate("checksum", observation="step-checksum")
        self.assert_gate(proc, receipt, status="rejected", reason="observation-mismatch")
        self.assertEqual(receipt["requested_observation"], "step-checksum")
        self.assertEqual(receipt["stages"], {})

    def test_absent_profile_is_not_logical_rejection(self):
        proc, receipt = self.run_gate("absent")
        self.assert_gate(proc, receipt, status="absent")
        self.assertEqual(receipt["stages"], {})


@unittest.skipUnless(ARCHIVE, "Set SCALAR_RULE_LEAN_ARCHIVE to the pinned release ZIP")
class RealCheckerCase(GateHarness):
    def setUp(self):
        super().setUp()
        self.profiles = Path(os.environ.get("SCALAR_RULE_LEAN_PROFILES", str(PROFILES)))

    def write_candidate(self, name, text):
        candidate = self.root / f"{name}.lean"
        candidate.write_text(text)
        return candidate

    def test_exact_theorem_and_mandatory_replay(self):
        proc, receipt = self.run_gate("first", profiles=self.profiles)
        self.assert_gate(proc, receipt, status="accepted")
        self.assertTrue(receipt["export_audit"]["exact_type"])
        self.assertTrue(set(receipt["export_audit"]["axioms"]) <= set(receipt["allowed_axioms"]))
        self.assertIn("Init.Data.BitVec.Lemmas", receipt["header_audit"]["closure"])
        self.assertIn("lib/lean/Init/Data/BitVec/Lemmas.olean", receipt["import_artifacts"])
        for role in ("official_export", "nanoda"):
            self.assertTrue(receipt["stages"][role]["accepted"])
            self.assertEqual(receipt["stages"][role]["exit"], 0)
        for record in (receipt["candidate"], receipt["export"], *receipt["checkers"].values(),
                       *(s["stdout"] for s in receipt["stages"].values()),
                       *(s["stderr"] for s in receipt["stages"].values())):
            self.assertEqual(record["sha256"], hashlib.sha256(Path(record["path"]).read_bytes()).hexdigest())

        # A previous accepted receipt must not supply a missing mandatory verdict.
        manifest = json.loads(self.profiles.read_text())
        manifest["profiles"][TOOLCHAIN]["nanoda"]["path"] = str(self.root / "missing-nanoda")
        missing = self.root / "missing.json"
        missing.write_text(json.dumps(manifest))
        proc, current = self.run_gate("second", profiles=missing)
        self.assert_gate(proc, current, status="absent")
        self.assertNotIn("export", current)
        self.assertEqual(current["stages"], {})
        self.assertEqual(json.loads((self.root / "first/receipt.json").read_text()), receipt)

    def test_weaker_statement_with_same_name(self):
        weaker = ACCEPTED.read_text().replace(SIGNATURE, "(x y : BitVec 64) (_h : y = 0#64) :")
        proc, receipt = self.run_gate("weaker", self.write_candidate("weak", weaker), self.profiles)
        self.assert_gate(proc, receipt, status="rejected", reason="theorem-type-mismatch")
        self.assertFalse(receipt["export_audit"]["exact_type"])
        self.assertNotIn("official_export", receipt["stages"])

    def test_extra_import(self):
        source = ACCEPTED.read_text().replace("import Init.Data.BitVec.Lemmas", "import Init.Data.BitVec.Lemmas\nimport Init")
        proc, receipt = self.run_gate("imports", self.write_candidate("extra", source), self.profiles)
        self.assert_gate(proc, receipt, status="rejected", reason="import-mismatch")
        self.assertNotIn("lean", receipt["stages"])

    def test_transitive_axiom_and_sorry(self):
        prefix, declaration = ACCEPTED.read_text().split("theorem xorCancel64", 1)
        signature, _ = declaration.split(":=", 1)
        for name, helper, axiom in (
            ("admitted", f"theorem dependency : {PROP} := sorry", "sorryAx"),
            ("undeclared", f"axiom dependency : {PROP}", "ScalarRewriteRules.dependency"),
        ):
            with self.subTest(name=name):
                source = f"{prefix}{helper}\n\ntheorem xorCancel64{signature}:= dependency x y\n\nend ScalarRewriteRules\n"
                proc, receipt = self.run_gate(name, self.write_candidate(name, source), self.profiles)
                self.assert_gate(proc, receipt, status="rejected", reason="unapproved-axiom")
                self.assertTrue(receipt["export_audit"]["exact_type"])
                self.assertIn(axiom, receipt["export_audit"]["axioms"])
                self.assertNotIn("nanoda", receipt["stages"])


if __name__ == "__main__":
    unittest.main()

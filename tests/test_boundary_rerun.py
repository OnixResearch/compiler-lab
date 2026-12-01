"""Exercise boundary selection with two real Cargo projects and no external crates."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "validation/corpus_structural/project"


class BoundaryRerunTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        area = tempfile.TemporaryDirectory()
        cls.addClassCleanup(area.cleanup)
        root = Path(area.name) / "checkout"
        shutil.copytree(PROJECT, root, ignore=shutil.ignore_patterns("target"))
        cls.runner = root / "nix/run-boundary-tests.py"
        cls.runner.parent.mkdir()
        shutil.copyfile(ROOT / "nix/run-boundary-tests.py", cls.runner)
        tests = root / "tests"
        tests.mkdir()
        (tests / "source_languages.rs").write_text(
            "#[test]\n#[ignore]\nfn wraps_at_word_boundary() {\n"
            "    assert_eq!(structural_features::features(u64::MAX, &[1]), 2);\n}\n"
        )
        cls.env = dict(os.environ, CARGO_HOME=str(root / "cargo-home"),
                       CARGO_TARGET_DIR=str(root / "cargo-target"), CARGO_NET_OFFLINE="true")

    def invoke(self, *args):
        return subprocess.run([sys.executable, self.runner, *args], cwd=PROJECT, env=self.env,
                              text=True, capture_output=True, timeout=120)

    def test_executes_its_own_target_from_another_project(self):
        result = self.invoke("--exact", "wraps_at_word_boundary", "--format=terse")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("test result: ok. 1 passed", result.stdout)

    def test_empty_execution_fails_but_discovery_remains_available(self):
        empty = self.invoke("--exact", "wraps_at_word_boundary", "--skip", "wraps_at_word_boundary")
        self.assertNotEqual(empty.returncode, 0)
        self.assertIn("test result: ok. 0 passed", empty.stdout)
        self.assertIn("Use --list", empty.stderr)
        listing = self.invoke("--list", "--exact", "wraps_at_word_boundary")
        self.assertEqual(listing.returncode, 0, listing.stderr)
        self.assertIn("wraps_at_word_boundary: test", listing.stdout)


if __name__ == "__main__":
    unittest.main()

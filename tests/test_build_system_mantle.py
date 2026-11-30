"""Check Mantle test verdicts against Cargo workspace transcripts."""

import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
ADMIT = runpy.run_path(str(ROOT / "nix/build-system-mantle.py"))["workspace_tests_passed"]


class WorkspaceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        area = tempfile.TemporaryDirectory()
        cls.addClassCleanup(area.cleanup)
        root = Path(area.name)
        cls.project = root / "workspace"
        shutil.copytree(ROOT / "src/validation/corpus_fixtures/workspace", cls.project,
                        ignore=shutil.ignore_patterns("target"))
        cls.env = dict(os.environ, CARGO_HOME=str(root / "cargo-home"), CARGO_NET_OFFLINE="true",
                       CARGO_TARGET_DIR=str(root / "target"), CARGO_TERM_COLOR="never")

    def transcript(self, *args):
        command = ["cargo", "test", "-vv", "--locked", "--offline", "--workspace", *args]
        result = subprocess.run(command, cwd=self.project, env=self.env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
        self.assertEqual(result.returncode, 0, result.stdout)
        return result.stdout.splitlines()

    def test_empty_target_does_not_cancel_real_tests(self):
        lines = self.transcript()
        self.assertIn("running 0 tests", lines)
        self.assertTrue(ADMIT(lines))
        self.assertFalse(ADMIT([*lines, "running 1 test"]))
        self.assertFalse(ADMIT([*lines, "running 1 test", "test result: FAILED. 0 passed; 1 failed;"]))

    def test_zero_exit_does_not_admit_empty_or_filtered_execution(self):
        for name in ["no_such_corpus_test", "exact_answer"]:
            with self.subTest(name=name):
                self.assertFalse(ADMIT(self.transcript(name)))


if __name__ == "__main__":
    unittest.main()

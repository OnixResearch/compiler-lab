import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class LeanMinimizeTest(unittest.TestCase):
    def test_fixture_reduces_and_replays(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    out,
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertEqual(
                process.returncode, 0, process.stdout + process.stderr
            )
            report = json.loads((Path(out) / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            self.assertTrue(report["marker_present"])
            self.assertEqual(report["original_guard"]["exit"], 0)
            self.assertEqual(report["minimize"]["exit"], 0)
            self.assertEqual(report["reduced_guard"]["exit"], 0)
            self.assertLess(report["reduced_bytes"], report["original_bytes"])
            self.assertIn("#guard_msgs", (Path(out) / "reduced.lean").read_text())


if __name__ == "__main__":
    unittest.main()

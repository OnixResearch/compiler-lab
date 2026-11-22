"""Check that the planted-bug driver refuses an unsafe control campaign."""

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DRIVER = ROOT / "nix/planted-bugs.py"
FAKE = """\
#!/usr/bin/env python3
import json, pathlib, sys
argv = sys.argv[1:]
out = pathlib.Path(argv[argv.index("--out") + 1])
out.mkdir(parents=True, exist_ok=True)
report = {
    "completed_cases": 1, "failed_cases": FAILED, "unverified_cases": 0,
    "results": [{"passed": PASSED, "seed": 1,
                 "observations": [{"backend": "clif", "outcome": "OUTCOME"}]}],
}
(out / "campaign.json").write_text(json.dumps(report))
sys.exit(CODE)
"""


def run_driver(control, out):
    return subprocess.run(
        [sys.executable, str(DRIVER), "--cases", "1", "--size", "24",
         "--control", str(control), "--work", str(out / "work"), "--out", str(out / "report")],
        capture_output=True, text=True, timeout=120,
    )


class ControlGate(unittest.TestCase):
    def setUp(self):
        self.work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(subprocess.run, ["rm", "-r", str(self.work)])

    def fake(self, failed, passed, outcome, code):
        path = self.work / "fake"
        text = FAKE
        for name, value in [("FAILED", failed), ("PASSED", passed),
                            ("OUTCOME", outcome), ("CODE", code)]:
            text = text.replace(name, str(value))
        path.write_text(text)
        path.chmod(0o755)
        return path

    def test_a_control_mismatch_stops_the_run(self):
        # An unchanged build that reports a wrong result shows a broken environment.
        process = run_driver(self.fake(1, "False", "mismatch", 1), self.work)
        self.assertEqual(process.returncode, 1, process.stderr)
        self.assertIn("The unchanged build fails the scalar control", process.stderr)

    def test_a_missing_control_binary_names_its_path(self):
        missing = self.work / "absent"
        process = run_driver(missing, self.work / "second")
        self.assertEqual(process.returncode, 1, process.stderr)
        self.assertIn(f"The control binary is absent at {missing}", process.stderr)


if __name__ == "__main__":
    unittest.main()

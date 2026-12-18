"""Check evidence boundaries for the nightly campaign drivers."""

import importlib.util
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


class CampaignCheckpoint(unittest.TestCase):
    def test_a_full_checkpoint_does_not_pass_or_include_an_uncommitted_tail(self):
        spec = importlib.util.spec_from_file_location("campaign", ROOT / "nix/campaign.py")
        campaign = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(campaign)
        with tempfile.TemporaryDirectory() as directory:
            out = pathlib.Path(directory)
            (out / "campaign-progress.json").write_text(json.dumps({
                "schema": 1, "status": "partial", "requested_cases": 1, "completed_cases": 1,
                "passed_cases": 1, "failed_cases": 0, "unverified_cases": 0,
            }))
            record = {"seed": 7, "passed": True, "observations": []}
            (out / "campaign-cases.jsonl").write_bytes(json.dumps(record).encode() + b"\n\xff")
            result = campaign.lane_evidence(out, 1, subprocess.CompletedProcess([], 0, stderr=""))
            self.assertEqual(result["outcome"], "error")
            self.assertEqual(result["completed_cases"], 1)
            self.assertEqual(result["failures"], [])


if __name__ == "__main__":
    unittest.main()

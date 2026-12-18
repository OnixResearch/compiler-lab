"""Check that a refused Wasm proof case stops before the kernel run."""

import json
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/debug/compiler-lab"
CASE = ROOT / "src/validation/wasm_proof/switch-with-loop.json"
DUPLICATE = ROOT / "src/validation/wasm_proof/switch-duplicate.json"
DENSE = ROOT / "src/validation/wasm_proof/switch-dense.json"


class AdmissionGateTest(unittest.TestCase):
    def test_a_refused_case_answers_without_a_kernel_run(self):
        if not BINARY.exists():
            self.skipTest("Build the compiler-lab binary first")
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "refused"
            start = time.monotonic()
            result = subprocess.run(
                [BINARY, "validate", "wasm-proof", "--case", str(CASE),
                 "--proofs-root", str(ROOT / "absent-proofs-root"),
                 "--timeout-ms", "600000", "--out", str(out)],
                capture_output=True, text=True, check=False, timeout=120,
            )
            elapsed = time.monotonic() - start
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["outcome"], "unsupported", result.stdout)
            self.assertIn("loop step", report["detail"])
            self.assertFalse((out / "proof").exists())
            self.assertLess(elapsed, 60.0)

    def test_an_invalid_case_names_its_reason(self):
        if not BINARY.exists():
            self.skipTest("Build the compiler-lab binary first")
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "duplicate"
            subprocess.run(
                [BINARY, "validate", "wasm-proof", "--case", str(DUPLICATE),
                 "--proofs-root", str(ROOT / "absent-proofs-root"),
                 "--timeout-ms", "600000", "--out", str(out)],
                capture_output=True, text=True, check=False, timeout=120,
            )
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["outcome"], "unsupported")
            self.assertEqual(report["detail"], "Switch 0 repeats label 300")

    def test_a_refused_session_also_refuses_at_replay(self):
        if not BINARY.exists():
            self.skipTest("Build the compiler-lab binary first")
        with tempfile.TemporaryDirectory() as directory:
            kept = Path(directory) / "kept"
            subprocess.run(
                [BINARY, "validate", "wasm-proof", "--case", str(DENSE),
                 "--proofs-root", str(ROOT / "absent-proofs-root"),
                 "--timeout-ms", "600000", "--out", str(kept)],
                capture_output=True, text=True, check=False, timeout=120,
            )
            replay = Path(directory) / "replay"
            subprocess.run(
                [BINARY, "validate", "wasm-proof", "--recheck", str(kept),
                 "--proofs-root", str(ROOT / "absent-proofs-root"),
                 "--timeout-ms", "600000", "--out", str(replay)],
                capture_output=True, text=True, check=False, timeout=120,
            )
            report = json.loads((replay / "report.json").read_text())
            self.assertEqual(report["outcome"], "unsupported")
            self.assertIn("label span below 256", report["detail"])
            self.assertFalse((replay / "proof").exists())


if __name__ == "__main__":
    unittest.main()

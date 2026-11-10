"""Check combinational RTL admission, binding refusal, and retained replay."""

import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "target/debug/compiler-lab"
FIXTURES = ROOT / "src/validation/rtl_equivalence/fixtures"
TOOLS = all(shutil.which(tool) for tool in ("yosys", "iverilog", "vvp"))


def fixture(name):
    return FIXTURES / name


@unittest.skipUnless(TOOLS, "yosys, iverilog, and vvp are absent")
class RtlEquivalenceTests(unittest.TestCase):
    def run_check(self, out, *arguments):
        return subprocess.run(
            [
                str(LAB),
                "validate",
                "rtl-equivalence",
                "--reference",
                str(fixture("reference.v")),
                "--out",
                str(out),
                "--timeout-ms",
                "120000",
                *arguments,
            ],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )

    def report(self, out):
        return json.loads((out / "report.json").read_text())

    def test_two_independent_implementations_pass_simulation_and_solver(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "run"
            result = self.run_check(
                out,
                "--candidate",
                str(fixture("candidate-direct.v")),
                "--candidate",
                str(fixture("candidate-mask.v")),
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            report = self.report(out)
            self.assertEqual(report["outcome"], "pass")
            self.assertEqual(
                [(item["candidate"], item["stage"]) for item in report["observations"]],
                [(0, "simulation"), (0, "equivalence"), (1, "simulation"), (1, "equivalence")],
            )
            self.assertIn("not a Lean or HOL kernel proof", report["trust_boundary"])
            self.assertEqual(report["contract"]["domain"], "All 2^128 input valuations.")
            self.assertIn("signed two's complement", report["contract"]["signedness"])

    def test_signedness_and_shift_mask_mutations_reject(self):
        for name in ("bad-signedness.v", "bad-shift-mask.v"):
            with tempfile.TemporaryDirectory() as directory:
                out = Path(directory) / "run"
                result = self.run_check(out, "--candidate", str(fixture(name)))
                self.assertNotEqual(result.returncode, 0)
                report = self.report(out)
                self.assertEqual(report["outcome"], "fail")
                self.assertTrue(
                    any(item["stage"] == "simulation" for item in report["observations"])
                )

    def test_a_mutation_outside_the_stored_vectors_needs_the_solver(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "run"
            result = self.run_check(
                out, "--candidate", str(fixture("bad-outside-vectors.v"))
            )
            self.assertNotEqual(result.returncode, 0)
            report = self.report(out)
            stages = {item["stage"]: item["outcome"] for item in report["observations"]}
            self.assertEqual(stages["simulation"], "pass")
            self.assertEqual(stages["equivalence"], "fail")
            self.assertIn("counterexample", report["observations"][1]["detail"])

    def test_a_changed_closure_or_parameter_refuses_the_retained_binding(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "first"
            result = self.run_check(out, "--candidate", str(fixture("candidate-direct.v")))
            self.assertEqual(result.returncode, 0, result.stderr)
            binding = self.report(out)["request"]["binding_sha256"]
            for index, extra in enumerate((
                ["--candidate-include", str(fixture("helper.v"))],
                ["--parameter", "MASK=63"],
            )):
                refused = self.run_check(
                    Path(directory) / f"second-{index}",
                    "--candidate",
                    str(fixture("candidate-direct.v")),
                    *extra,
                    "--expect-binding-sha256",
                    binding,
                )
                self.assertNotEqual(refused.returncode, 0)
                self.assertIn("binding", refused.stderr.lower())

    def test_a_substituted_reference_refuses_the_binding(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first"
            result = self.run_check(first, "--candidate", str(fixture("candidate-direct.v")))
            self.assertEqual(result.returncode, 0, result.stderr)
            binding = self.report(first)["request"]["binding_sha256"]
            refused = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "rtl-equivalence",
                    "--reference",
                    str(fixture("candidate-mask.v")),
                    "--candidate",
                    str(fixture("candidate-direct.v")),
                    "--expect-binding-sha256",
                    binding,
                    "--out",
                    str(Path(directory) / "second"),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("binding", refused.stderr.lower())

    def test_retained_replay_reproduces_the_admission(self):
        with tempfile.TemporaryDirectory() as directory:
            retained = Path(directory) / "retained"
            result = self.run_check(
                retained, "--candidate", str(fixture("candidate-direct.v"))
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            replay = Path(directory) / "replay"
            replayed = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "rtl-equivalence",
                    "--replay",
                    str(retained),
                    "--out",
                    str(replay),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(replayed.returncode, 0, replayed.stderr)
            report = self.report(replay)
            self.assertEqual(report["outcome"], "pass")
            self.assertEqual(report["request"]["binding_sha256"],
                             self.report(retained)["request"]["binding_sha256"])
            self.assertEqual(report["replay_of"], str(retained))

    def test_a_changed_retained_source_refuses_replay(self):
        with tempfile.TemporaryDirectory() as directory:
            retained = Path(directory) / "retained"
            result = self.run_check(
                retained, "--candidate", str(fixture("candidate-direct.v"))
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            source = retained / "source/reference/reference-0000.v"
            source.write_text(source.read_text().replace(">>> shift", ">> shift"))
            replay = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "rtl-equivalence",
                    "--replay",
                    str(retained),
                    "--out",
                    str(Path(directory) / "replay"),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(replay.returncode, 0)
            self.assertIn("recorded digest", replay.stderr)

    def test_a_missing_engine_is_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "run"
            result = self.run_check(
                out,
                "--candidate",
                str(fixture("candidate-direct.v")),
                "--yosys",
                "/nonexistent/yosys",
            )
            self.assertNotEqual(result.returncode, 0)
            report = self.report(out)
            self.assertEqual(report["outcome"], "unavailable")
            self.assertEqual(report["observations"][0]["stage"], "tools")


if __name__ == "__main__":
    unittest.main()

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

    def test_invalid_port_ranges_stop_at_interface(self):
        ranges = (
            "[18446744073709551615:0]",
            "[0:18446744073709551615]",
            "] [63:0]",
        )
        for lane in ("rtl-equivalence", "rtl-synthesis"):
            for span in ranges:
                for port in ("x", "y", "out"):
                    with self.subTest(lane=lane, span=span, port=port):
                        with tempfile.TemporaryDirectory() as directory:
                            root = Path(directory)
                            candidate = root / "candidate.v"
                            declarations = ", ".join(
                                f"{'output' if name == 'out' else 'input'} "
                                f"{span if name == port else '[63:0]'} {name}"
                                for name in ("x", "y", "out")
                            )
                            candidate.write_text(
                                f"module signed_scale({declarations});\n"
                                "assign out = $signed(x) >>> (y & 63);\n"
                                "endmodule\n"
                            )
                            out = root / "run"
                            result = subprocess.run(
                                [
                                    str(LAB), "validate", lane,
                                    "--reference", str(fixture("reference.v")),
                                    "--candidate", str(candidate),
                                    "--min-free-mib", "128",
                                    "--max-storage-mib", "64",
                                    "--out", str(out),
                                ],
                                cwd=ROOT,
                                capture_output=True,
                                text=True,
                                timeout=120,
                            )
                            self.assertEqual(
                                result.returncode, 1, result.stdout + result.stderr
                            )
                            report = self.report(out)
                            self.assertEqual(report["outcome"], "unsupported")
                            self.assertEqual(
                                [
                                    (row["stage"], row["outcome"])
                                    for row in report["observations"]
                                ],
                                [("interface", "unsupported")],
                            )

    def test_literal_port_shapes_match_the_scalar_contract(self):
        shapes = (
            ("[7:0][7:0]", "", "pass"),
            ("[63:0][0:0]", "", "pass"),
            ("[6_3:0_0]", "", "pass"),
            ("[+63:+0]", "", "pass"),
            ("[31:-32]", "", "pass"),
            ("[-64:-1]", "", "pass"),
            ("[31:-31]", "", "unsupported"),
            ("[3_1:0]", "", "unsupported"),
            ("[63:0][1:0]", "", "unsupported"),
            ("[63:0]", "[1:0]", "unsupported"),
            ("[18446744073709551614:0][1:0]", "", "unsupported"),
        )
        for lane in ("rtl-equivalence", "rtl-synthesis"):
            for packed, unpacked, expected in shapes:
                for port in ("x", "y", "out"):
                    with self.subTest(lane=lane, packed=packed, unpacked=unpacked, port=port):
                        with tempfile.TemporaryDirectory() as directory:
                            root = Path(directory)
                            candidate = root / "candidate.v"
                            declarations = ", ".join(
                                f"{'output' if name == 'out' else 'input'} "
                                f"{packed if name == port else '[63:0]'} {name} "
                                f"{unpacked if name == port else ''}"
                                for name in ("x", "y", "out")
                            )
                            candidate.write_text(
                                f"module signed_scale({declarations});\n"
                                "wire signed [63:0] sx = x;\n"
                                "assign out = sx >>> (y & 64'd63);\n"
                                "endmodule\n"
                            )
                            out = root / "run"
                            result = subprocess.run(
                                [
                                    str(LAB), "validate", lane,
                                    "--reference", str(fixture("reference.v")),
                                    "--candidate", str(candidate),
                                    "--min-free-mib", "128", "--max-storage-mib", "64",
                                    "--out", str(out),
                                ],
                                cwd=ROOT, capture_output=True, text=True, timeout=120,
                            )
                            self.assertEqual(
                                result.returncode, 0 if expected == "pass" else 1,
                                result.stdout + result.stderr,
                            )
                            report = self.report(out)
                            self.assertEqual(report["outcome"], expected)
                            if expected == "unsupported":
                                self.assertEqual(
                                    [(row["stage"], row["outcome"]) for row in report["observations"]],
                                    [("interface", "unsupported")],
                                )
                            else:
                                stages = (
                                    ("simulation", "equivalence")
                                    if lane == "rtl-equivalence"
                                    else ("synthesis", "netlist-simulation", "netlist-equivalence")
                                )
                                self.assertEqual(
                                    {row["stage"]: row["outcome"] for row in report["observations"]},
                                    {stage: "pass" for stage in stages},
                                )

    def test_named_ports_run_in_any_declaration_order(self):
        orders = (
            ("x", "out", "y"),
            ("y", "x", "out"),
            ("y", "out", "x"),
            ("out", "x", "y"),
            ("out", "y", "x"),
        )
        for lane in ("rtl-equivalence", "rtl-synthesis"):
            for ports in orders:
                with self.subTest(lane=lane, ports=ports):
                    with tempfile.TemporaryDirectory() as directory:
                        root = Path(directory)
                        candidate = root / "candidate.v"
                        declarations = ", ".join(
                            f"{'output' if name == 'out' else 'input'} [63:0] {name}"
                            for name in ports
                        )
                        candidate.write_text(
                            f"module signed_scale({declarations});\n"
                            "wire signed [63:0] sx = x;\n"
                            "assign out = sx >>> {58'b0, y[5:0]};\n"
                            "endmodule\n"
                        )
                        out = root / "run"
                        result = subprocess.run(
                            [
                                str(LAB), "validate", lane,
                                "--reference", str(fixture("reference.v")),
                                "--candidate", str(candidate),
                                "--min-free-mib", "128",
                                "--max-storage-mib", "64",
                                "--out", str(out),
                            ],
                            cwd=ROOT,
                            capture_output=True,
                            text=True,
                            timeout=120,
                        )
                        self.assertEqual(
                            result.returncode, 0, result.stdout + result.stderr
                        )
                        report = self.report(out)
                        self.assertEqual(report["outcome"], "pass")
                        stages = (
                            ("simulation", "equivalence")
                            if lane == "rtl-equivalence"
                            else ("synthesis", "netlist-simulation", "netlist-equivalence")
                        )
                        self.assertEqual(
                            {row["stage"]: row["outcome"] for row in report["observations"]},
                            {stage: "pass" for stage in stages},
                        )

    def test_custom_module_runs_source_and_netlist_simulation_and_replay(self):
        for lane in ("rtl-equivalence", "rtl-synthesis"):
            for parameterized, escaped_source, escaped_request in (
                (False, False, False), (False, False, True),
                (False, True, False), (False, True, True),
                (True, False, False), (True, False, True),
                (True, True, False), (True, True, True),
            ):
                with self.subTest(
                    lane=lane, parameterized=parameterized,
                    escaped_source=escaped_source, escaped_request=escaped_request,
                ):
                    with tempfile.TemporaryDirectory() as directory:
                        root = Path(directory)
                        reference = root / "reference.v"
                        candidate = root / "candidate.v"
                        reference_text = fixture("reference.v").read_text().replace(
                            "module signed_scale", "module alternate_scale", 1
                        )
                        if parameterized:
                            reference_text = reference_text.replace(
                                "(input", "#(parameter MASK = 0) (input", 1
                            ).replace("{58'b0, y[5:0]}", "(y & MASK)", 1)
                        if escaped_source:
                            reference_text = reference_text.replace(
                                "module alternate_scale", "module \\alternate_scale ", 1
                            )
                        reference.write_text(reference_text)
                        selected = (
                            "candidate-parameter.v"
                            if parameterized
                            else "candidate-direct.v"
                        )
                        candidate_text = fixture(selected).read_text().replace(
                            "module signed_scale", "module alternate_scale", 1
                        )
                        parameters = []
                        if parameterized:
                            candidate_text = candidate_text.replace(
                                "parameter MASK = 63", "parameter MASK = 0", 1
                            ).replace("module alternate_scale #", "module alternate_scale#", 1)
                            candidate_text += (
                                "module signed_scale(input [63:0] x, "
                                "input [63:0] y, output [63:0] out);\n"
                                "assign out = 64'b0;\nendmodule\n"
                            )
                            parameters = [" MASK=63 "]
                        declared_module = "\\alternate_scale " if escaped_source else "alternate_scale"
                        requested_module = "\\alternate_scale" if escaped_request else "alternate_scale"
                        candidate_text = candidate_text.replace(
                            "module alternate_scale",
                            f"module/* boundary */\t\n{declared_module}/* boundary */\r\n",
                            1,
                        )
                        candidate_text = candidate_text.replace(
                            "input [63:0] x",
                            "/* input [7:0] x */ input [63/* high */:/* low */0] x",
                            1,
                        )
                        candidate.write_text(candidate_text)
                        retained = root / "retained"
                        binding = None
                        previous = retained
                        for mode in ("fresh", "replay", "replay-again"):
                            out = retained if mode == "fresh" else root / mode
                            arguments = [
                                str(LAB),
                                "validate",
                                lane,
                                "--module",
                                f" {requested_module} ",
                                "--out",
                                str(out),
                                "--min-free-mib",
                                "128",
                                "--max-storage-mib",
                                "64",
                            ]
                            if mode == "fresh":
                                arguments += [
                                    "--reference",
                                    str(reference),
                                    "--candidate",
                                    str(candidate),
                                ]
                                for parameter in parameters:
                                    arguments += ["--parameter", parameter]
                            else:
                                if mode == "replay":
                                    reference.unlink()
                                    candidate.unlink()
                                else:
                                    shutil.rmtree(retained)
                                arguments += ["--replay", str(previous)]
                            result = subprocess.run(
                                arguments,
                                cwd=ROOT,
                                capture_output=True,
                                text=True,
                                timeout=120,
                            )
                            self.assertEqual(
                                result.returncode, 0, result.stdout + result.stderr
                            )
                            report = self.report(out)
                            self.assertEqual(report["outcome"], "pass")
                            stages = (
                                ("simulation", "equivalence")
                                if lane == "rtl-equivalence"
                                else (
                                    "synthesis",
                                    "netlist-simulation",
                                    "netlist-equivalence",
                                )
                            )
                            self.assertEqual(
                                {row["stage"]: row["outcome"] for row in report["observations"]},
                                {stage: "pass" for stage in stages},
                            )
                            if mode == "fresh":
                                binding = report["request"]["binding_sha256"]
                            else:
                                self.assertEqual(report["request"]["binding_sha256"], binding)
                            previous = out

    def test_missing_reference_parameter_is_a_harness_error(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "run"
            result = subprocess.run(
                [
                    str(LAB), "validate", "rtl-synthesis",
                    "--reference", str(fixture("reference.v")),
                    "--candidate", str(fixture("candidate-parameter.v")),
                    "--parameter", "MASK=63",
                    "--out", str(out),
                    "--min-free-mib", "128",
                    "--max-storage-mib", "64",
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
                timeout=120,
            )
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            report = self.report(out)
            self.assertEqual(report["outcome"], "harness_error")
            self.assertEqual(
                {row["stage"]: row["outcome"] for row in report["observations"]},
                {
                    "synthesis": "pass",
                    "netlist-simulation": "pass",
                    "netlist-equivalence": "harness_error",
                },
            )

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
            witness = report["witnesses"][0]
            x, y = witness["input"]
            signed = x - (1 << 64) if x & (1 << 63) else x
            self.assertEqual(witness["expected"], (signed >> (y & 63)) & ((1 << 64) - 1))
            self.assertNotEqual(witness["actual"], witness["expected"])
            self.assertEqual(witness["replay_actual"], witness["actual"])
            self.assertTrue(witness["reproduced"])
            self.assertEqual(witness["replay_outcome"], "pass")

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

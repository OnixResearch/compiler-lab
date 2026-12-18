"""Check encoded Fursoy Zbb defects, corrected execution, and retained replay."""

import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "extensions/fursoy_zbb"
SPEC = importlib.util.spec_from_file_location("fursoy_zbb_reference", FIXTURE / "reference.py")
reference = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(reference)
TOOLS = all(shutil.which(name) for name in ("verilator", "c++", "make"))


def case(instruction, a, b=0):
    return {"instruction": f"0x{instruction:08x}", "a": f"0x{a:016x}", "b": f"0x{b:016x}"}


class ZbbReferenceTests(unittest.TestCase):
    def test_signed_and_unsigned_extrema_have_distinct_results(self):
        for instruction, operation, result in (
            (0x0A20C1B3, "min", "ffffffffffffffff"),
            (0x0A20D1B3, "minu", "0000000000000001"),
            (0x0A20E1B3, "max", "0000000000000001"),
            (0x0A20F1B3, "maxu", "ffffffffffffffff"),
        ):
            with self.subTest(operation=operation):
                actual = reference.expected(case(instruction, (1 << 64) - 1, 1))
                self.assertEqual(actual["operation"], operation)
                self.assertEqual(actual["result"], result)
                self.assertEqual((actual["rd"], actual["rs1"], actual["rs2"]), (3, 1, 2))

    def test_count_operations_preserve_zero_and_word_boundaries(self):
        operands = (0, 1, 1 << 31, 1 << 32, 1 << 63, (1 << 64) - 1)
        for instruction, results in (
            (0x60009093, (64, 63, 32, 31, 0, 0)),
            (0x60109093, (64, 0, 31, 32, 63, 0)),
            (0x60209093, (0, 1, 1, 1, 1, 64)),
        ):
            for operand, result in zip(operands, results):
                with self.subTest(instruction=instruction, operand=operand):
                    actual = reference.expected(case(instruction, operand))
                    self.assertEqual(actual["result"], f"{result:016x}")
                    self.assertTrue(actual["legal"])

    def test_illegal_prefixes_do_not_absorb_legal_neighbors(self):
        for instruction in (0x30009093, 0x30109093, 0x30209093, 0x60309093, 0x60609093, 0x60709093):
            with self.subTest(instruction=instruction):
                actual = reference.expected(case(instruction, 1))
                self.assertFalse(actual["legal"])
                self.assertEqual(actual["exc_cause"], 2)
        for instruction in (0x60409093, 0x60509093, 0x00109093):
            with self.subTest(legal_neighbor=instruction):
                with self.assertRaises(ValueError):
                    reference.expected(case(instruction, 1))

    def test_absent_simulator_cannot_pass_the_controls(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "out"
            environment = dict(os.environ, PATH=str(Path(directory) / "absent-tools"))
            process = subprocess.run(
                [sys.executable, str(FIXTURE / "qualify.py"), "--out", str(out)],
                cwd=ROOT, env=environment, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["outcome"], "unavailable")
            self.assertEqual(report["candidates"], [])
            self.assertEqual(report["formal_equivalence"]["outcome"], "unverified")


@unittest.skipUnless(TOOLS, "verilator, c++, and make are absent")
class ZbbDecoderTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-zbb-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name)
        cls.original = cls.root / "fixture"
        shutil.copytree(FIXTURE, cls.original, ignore=shutil.ignore_patterns("__pycache__"))
        support = cls.root / "fursoy_runtime.py"
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", support)
        cls.out = cls.root / "first"
        process = subprocess.run(
            [sys.executable, str(cls.original / "qualify.py"), "--out", str(cls.out)],
            cwd=ROOT, capture_output=True, text=True, timeout=660,
        )
        if process.returncode != 0:
            raise AssertionError(process.stdout + process.stderr)
        cls.report = json.loads((cls.out / "report.json").read_text())
        cls.candidates = {item["name"]: item for item in cls.report["candidates"]}
        shutil.rmtree(cls.original)
        support.unlink()

    def test_encoded_original_and_mutations_fail_their_obligations(self):
        for name, operations in (
            ("original", {"minu", "max", "clz", "ctz", "cpop", "illegal"}),
            ("swapped-minmax", {"minu", "max"}),
            ("unary-prefix", {"clz", "ctz", "cpop", "illegal"}),
        ):
            with self.subTest(candidate=name):
                candidate = self.candidates[name]
                self.assertEqual(candidate["outcome"], "fail")
                failures = [candidate["samples"][index] for index in candidate["mismatches"]]
                self.assertEqual({sample["expected"].get("operation", "illegal") for sample in failures}, operations)
        original = self.candidates["original"]
        for operation in ("minu", "max"):
            self.assertTrue(any(
                sample["expected"].get("operation") == operation
                and any(difference["field"] == "result" for difference in sample["differences"])
                for sample in original["samples"]
            ))

    def test_corrected_channels_agree_without_a_formal_pass(self):
        candidate = self.candidates["corrected"]
        self.assertEqual(candidate["sample_outcome"], "pass")
        self.assertEqual(candidate["outcome"], "unverified")
        self.assertEqual(candidate["formal_equivalence"], "not_checked")
        self.assertEqual(candidate["mismatches"], [])
        for slot in (0, 1):
            for operation, operand, result in (
                ("min", "8000000000000000", "8000000000000000"),
                ("maxu", "ffffffffffffffff", "ffffffffffffffff"),
                ("clz", "0000000000000000", "0000000000000040"),
                ("ctz", "0000000000000000", "0000000000000040"),
                ("cpop", "ffffffffffffffff", "0000000000000040"),
            ):
                with self.subTest(slot=slot, operation=operation):
                    matches = [
                        sample["actual"]["result"] for sample in candidate["samples"]
                        if sample["actual"]["slot"] == slot and sample["actual"]["input_valid"]
                        and sample["actual"]["operation"] == operation and sample["a"] == "0x" + operand
                    ]
                    self.assertEqual(set(matches), {result})

    def test_retained_replay_preserves_failures_without_original_inputs(self):
        replay = self.root / "replay"
        process = subprocess.run(
            [sys.executable, str(self.out / "inputs/qualify.py"), "--out", str(replay)],
            cwd=self.root, capture_output=True, text=True, timeout=660,
        )
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        report = json.loads((replay / "report.json").read_text())
        for first, second in zip(self.report["candidates"], report["candidates"]):
            with self.subTest(candidate=first["name"]):
                self.assertEqual(second["outcome"], first["outcome"])
                self.assertEqual(second["samples"], first["samples"])
                self.assertEqual(second["mismatches"], first["mismatches"])


if __name__ == "__main__":
    unittest.main()

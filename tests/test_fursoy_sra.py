"""Check separate Fursoy shift obligations, concrete witnesses, and retained replay."""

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
FIXTURE = ROOT / "extensions/fursoy_sra"
LAB = ROOT / "target/debug/compiler-lab"
SPEC = importlib.util.spec_from_file_location("fursoy_sra_reference", FIXTURE / "reference.py")
reference = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(reference)
TOOLS = LAB.is_file() and all(shutil.which(name) for name in ("verilator", "c++", "make", "sv2v", "yosys", "iverilog", "vvp"))


class ShiftReferenceTests(unittest.TestCase):
    def test_sra_preserves_sign_and_masks_high_count_bits(self):
        for count, wanted in (
            (0, 0x8000000000000000),
            (31, 0xFFFFFFFF00000000),
            (32, 0xFFFFFFFF80000000),
            (63, 0xFFFFFFFFFFFFFFFF),
            (64, 0x8000000000000000),
        ):
            self.assertEqual(reference.expected("sra", 0x8000000000000000, count), wanted)

    def test_sraw_ignores_high_operand_bits_and_extends_the_low_sign(self):
        for high in (0, 0x12345678, 0xFFFFFFFF):
            for count, wanted in ((0, 0xFFFFFFFF80000000), (31, 0xFFFFFFFFFFFFFFFF), (32, 0xFFFFFFFF80000000), (63, 0xFFFFFFFFFFFFFFFF)):
                x = (high << 32) | 0x80000000
                self.assertEqual(reference.expected("sraw", x, count), wanted)
            self.assertEqual(reference.expected("sraw", (high << 32) | 0x7FFFFFFF, 0), 0x7FFFFFFF)

    def test_absent_simulator_tools_cannot_admit_the_qualification(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "out"
            process = subprocess.run(
                [sys.executable, str(FIXTURE / "qualify.py"), "--compiler-lab", str(LAB), "--out", str(out)],
                cwd=ROOT, env=dict(os.environ, PATH=str(Path(directory) / "absent-tools")),
                capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["outcome"], "unavailable")
            self.assertEqual(report["candidates"], [])


@unittest.skipUnless(TOOLS, "The native shift qualification tools are absent")
class ShiftQualificationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-sra-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name)
        original = cls.root / "fixture"
        shutil.copytree(FIXTURE, original, ignore=shutil.ignore_patterns("__pycache__"))
        support = cls.root / "fursoy_runtime.py"
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", support)
        checker = cls.root / "original-checker"
        shutil.copy2(LAB, checker)
        cls.out = cls.root / "first"
        process = subprocess.run(
            [sys.executable, str(original / "qualify.py"), "--compiler-lab", str(checker), "--out", str(cls.out)],
            cwd=ROOT, capture_output=True, text=True, timeout=1800,
        )
        if process.returncode != 0:
            raise AssertionError(process.stdout + process.stderr)
        cls.report = json.loads((cls.out / "report.json").read_text())
        cls.candidates = {(item["name"], item["operation"]): item for item in cls.report["candidates"]}
        shutil.rmtree(original)
        support.unlink()
        checker.unlink()

    def test_original_proves_both_separate_obligations(self):
        for operation, bits, mask in (("sra", 64, 63), ("sraw", 32, 31)):
            with self.subTest(operation=operation):
                candidate = self.candidates["original", operation]
                self.assertEqual(candidate["outcome"], "pass")
                self.assertEqual(candidate["sample_outcome"], "pass")
                self.assertEqual(candidate["equivalence_outcome"], "pass")
                contract = candidate["formal_equivalence"]["contract"]
                self.assertEqual(contract["operand_bits"], bits)
                self.assertEqual(contract["shift_mask"], mask)
                self.assertEqual(contract["result_bits"], 64)
                stages = {item["stage"]: item["outcome"] for item in candidate["formal_equivalence"]["observations"]}
                self.assertEqual(stages["equivalence"], "pass")

    def test_mutations_fail_their_own_obligations_with_raw_witnesses(self):
        failed = {
            ("logical-shift", "sra"), ("sign-fill", "sraw"),
            ("word-extension", "sraw"), ("shift-mask", "sra"), ("shift-mask", "sraw"),
        }
        for key, candidate in self.candidates.items():
            with self.subTest(candidate=key):
                self.assertEqual(candidate["outcome"], "fail" if key in failed else "pass")
                if key not in failed:
                    continue
                self.assertEqual(candidate["sample_outcome"], "fail")
                self.assertEqual(candidate["equivalence_outcome"], "fail")
                self.assertEqual({item["reproduced"] for item in candidate["witness_replay"]}, {True})
                for item in candidate["witness_replay"]:
                    x, y = item["input"]
                    sample = item["sample"]
                    self.assertEqual(int(sample["expected"], 16), reference.expected(key[1], x, y))
                    self.assertNotEqual(sample["actual"], sample["expected"])

    def test_retained_replay_preserves_bindings_without_original_checker(self):
        replay = self.root / "replay"
        process = subprocess.run(
            [sys.executable, str(self.out / "inputs/qualify.py"), "--out", str(replay)],
            cwd=self.root, capture_output=True, text=True, timeout=1800,
        )
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        report = json.loads((replay / "report.json").read_text())
        second = {(item["name"], item["operation"]): item for item in report["candidates"]}
        self.assertEqual(second.keys(), self.candidates.keys())
        for key, first in self.candidates.items():
            with self.subTest(candidate=key):
                current = second[key]
                self.assertEqual(current["outcome"], first["outcome"])
                self.assertEqual(current["binding_sha256"], first["binding_sha256"])
                self.assertEqual(current["formal_equivalence"]["request"]["binding_sha256"], first["formal_equivalence"]["request"]["binding_sha256"])
                self.assertEqual(current["source_closure"], first["source_closure"])
                self.assertEqual(current["converted_sha256"], first["converted_sha256"])
                if first["outcome"] == "fail":
                    self.assertEqual({item["reproduced"] for item in current["witness_replay"]}, {True})


if __name__ == "__main__":
    unittest.main()

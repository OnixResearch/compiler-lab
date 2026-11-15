"""Check FIFO replacement, reset epochs, bounded controls, and concrete replay."""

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
FIXTURE = ROOT / "extensions/fursoy_fifo"
LAB = ROOT / "target/debug/compiler-lab"
SPEC = importlib.util.spec_from_file_location("fursoy_fifo_reference", FIXTURE / "reference.py")
reference = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(reference)
TOOLS = LAB.is_file() and all(shutil.which(name) for name in ("verilator", "c++", "make", "sv2v", "yosys"))


def cycle(data=0, valid=0, ready=0, rst=0, flush=0):
    return {"rst": rst, "flush": flush, "in_valid": valid, "in_data": f"0x{data:02x}", "out_ready": ready}


class QueueReferenceTests(unittest.TestCase):
    def test_one_entry_full_replacement_keeps_the_new_item(self):
        case = {"id": "replacement", "capacity": 1, "cycles": [
            cycle(rst=1), cycle(0x31, valid=1), cycle(0xA7, valid=1, ready=1), cycle(), cycle(ready=1),
        ]}
        result = reference.expected(case)
        actual = {(row["cycle"], row["phase"]): row for row in result["trace"]}
        self.assertEqual(actual[2, "before"]["out_data"], "31")
        self.assertEqual(actual[2, "before"]["in_ready"], 1)
        self.assertEqual(actual[2, "after"]["out_data"], "a7")
        self.assertEqual(actual[3, "before"]["out_data"], "a7")
        self.assertEqual(actual[4, "before"]["out_data"], "a7")
        self.assertEqual(actual[4, "after"]["out_valid"], 0)
        self.assertEqual((result["accepted"], result["delivered"], result["pending"]), (2, 2, []))

    def test_non_power_of_two_queue_preserves_order_across_wraparound(self):
        cycles = [cycle(rst=1)]
        cycles += [cycle(value, valid=1) for value in (0x11, 0x22, 0x33)]
        cycles += [cycle(value, valid=1, ready=1) for value in (0x44, 0x55, 0x66, 0x77)]
        cycles += [cycle(ready=1) for _ in range(3)]
        case = {"id": "wrap", "capacity": 3, "cycles": cycles}
        result = reference.expected(case)
        delivered = [row["out_data"] for row in result["trace"] if row["phase"] == "before" and row["out_valid"] and cycles[row["cycle"]]["out_ready"]]
        self.assertEqual(delivered, ["11", "22", "33", "44", "55", "66", "77"])
        self.assertEqual((result["accepted"], result["delivered"], result["pending"]), (7, 7, []))
        self.assertIn("wraparound", result["covers"])

    def test_reset_and_flush_discard_items_without_transfers(self):
        for clear in ("rst", "flush"):
            with self.subTest(clear=clear):
                cycles = [cycle(rst=1), cycle(0x31, valid=1), cycle(0xA7, valid=1)]
                cycles += [cycle(0xFF, valid=1, ready=1, **{clear: 1}), cycle(ready=1)]
                result = reference.expected({"id": clear, "capacity": 2, "cycles": cycles})
                for row in result["trace"]:
                    if row["cycle"] == 3:
                        self.assertEqual((row["in_ready"], row["out_valid"], row["out_data"]), (0, 0, "00"))
                    if row["cycle"] == 4:
                        self.assertEqual((row["out_valid"], row["out_data"]), (0, "00"))
                self.assertEqual((result["accepted"], result["delivered"], result["discarded"], result["pending"]), (2, 0, 2, []))

    def test_stalled_data_survives_live_input_changes_and_release(self):
        cycles = [cycle(rst=1), cycle(0x31, valid=1), cycle(0xA7, valid=1)]
        cycles += [cycle(0x99, valid=1), cycle(0x55, valid=1), cycle(0x42, valid=1, ready=1)]
        result = reference.expected({"id": "stall", "capacity": 2, "cycles": cycles})
        before = [row for row in result["trace"] if row["phase"] == "before"]
        self.assertEqual([row["out_data"] for row in before[3:]], ["31", "31", "31"])
        self.assertEqual([row["in_ready"] for row in before[3:]], [0, 0, 1])
        self.assertEqual(result["trace"][-1]["out_data"], "a7")
        self.assertEqual(result["pending"], ["0xa7", "0x42"])

    def test_absent_tools_cannot_admit_the_fixture(self):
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


@unittest.skipUnless(TOOLS, "The native FIFO qualification tools are absent")
class FifoQualificationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-fifo-test-")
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
            cwd=ROOT, capture_output=True, text=True, timeout=2400,
        )
        if process.returncode != 0:
            raise AssertionError(process.stdout + process.stderr)
        cls.report = json.loads((cls.out / "report.json").read_text())
        cls.candidates = {(item["name"], item["capacity"]): item for item in cls.report["candidates"]}
        shutil.rmtree(original)
        support.unlink()
        checker.unlink()

    def test_original_and_equivalent_controls_establish_only_bounded_safety(self):
        for key in (("original", 1), ("original", 2), ("original", 3), ("pointer", 1), ("order", 1)):
            with self.subTest(profile=key):
                candidate = self.candidates[key]
                self.assertEqual((candidate["outcome"], candidate["sample_outcome"]), ("pass", "pass"))
                proof = candidate["bounded_safety"]
                self.assertEqual(proof["completeness"]["checked_bound"], 16)
                self.assertEqual(proof["completeness"]["unbounded"], "not-established")
                self.assertEqual({item["outcome"] for item in proof["safety"]}, {"proved"})
                self.assertEqual({item["outcome"] for item in proof["covers"]}, {"reached"})
                reached = {item["id"] for item in candidate["witness_replay"] if item["kind"] == "cover" and item["reproduced"]}
                self.assertEqual(reached, set(reference.COVER_IDS))
                self.assertEqual(set(candidate["native_covers"]), set(reference.COVER_IDS))
        self.assertEqual(self.report["induction"]["outcome"], "unverified")
        self.assertEqual(self.report["eventual_delivery"]["outcome"], "unverified")

    def test_each_mutation_refutes_its_named_property_with_concrete_replay(self):
        failed = {(name, capacity) for name in ("pointer", "count", "order", "stalled-data", "flush") for capacity in (1, 2, 3) if capacity != 1 or name not in ("pointer", "order")}
        for key in failed:
            with self.subTest(profile=key):
                candidate = self.candidates[key]
                self.assertEqual((candidate["outcome"], candidate["sample_outcome"]), ("fail", "fail"))
                target = candidate["target_property"]
                safety = {item["id"]: item["outcome"] for item in candidate["bounded_safety"]["safety"]}
                self.assertEqual(safety[target], "rejected")
                witnesses = [item for item in candidate["witness_replay"] if item["kind"] == "property" and item["id"] == target]
                self.assertTrue(witnesses)
                self.assertTrue(all(item["reproduced"] and item["ports_match"] for item in witnesses))

    def test_refused_cover_keeps_its_outcome_without_a_witness(self):
        contract = json.loads((self.out / "inputs/contracts/depth-1.json").read_text())
        cover_id = contract["covers"][0]["id"]
        contract["covers"][0]["signal"] = "absent_cover_signal"
        contract_path = self.root / "refused-cover.contract.json"
        contract_path.write_text(json.dumps(contract))
        out = self.root / "refused-cover"
        process = subprocess.run(
            [
                str(LAB), "validate", "rtl-protocol", "--contract", str(contract_path),
                "--rtl", str(self.out / "candidates/original/depth-1/candidate.v"),
                "--harness", str(self.out / "inputs/formal.v"), "--depth", "16",
                "--out", str(out), "--min-free-mib", "128", "--max-storage-mib", "64",
            ],
            cwd=self.root, capture_output=True, text=True, timeout=240,
        )
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "unverified")
        cover = next(item for item in report["covers"] if item["id"] == cover_id)
        self.assertEqual(cover["outcome"], "unsupported")
        self.assertNotIn("witness", cover)

    def test_retained_replay_preserves_source_and_checker_bindings(self):
        replay = self.root / "replay"
        process = subprocess.run(
            [sys.executable, str(self.out / "inputs/qualify.py"), "--out", str(replay)],
            cwd=self.root, capture_output=True, text=True, timeout=2400,
        )
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        report = json.loads((replay / "report.json").read_text())
        second = {(item["name"], item["capacity"]): item for item in report["candidates"]}
        self.assertEqual(second.keys(), self.candidates.keys())
        for key, first in self.candidates.items():
            with self.subTest(profile=key):
                current = second[key]
                self.assertEqual(current["outcome"], first["outcome"])
                self.assertEqual(current["binding_sha256"], first["binding_sha256"])
                self.assertEqual(current["samples"], first["samples"])
                self.assertEqual(current["witness_replay"], first["witness_replay"])


if __name__ == "__main__":
    unittest.main()

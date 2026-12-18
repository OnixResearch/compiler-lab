"""Check independent trap rules, CSR execution, mutation controls, and replay."""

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
FIXTURE = ROOT / "extensions/fursoy_traps"
SPEC = importlib.util.spec_from_file_location("fursoy_traps_reference", FIXTURE / "reference.py")
reference = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(reference)
TOOLS = all(shutil.which(name) for name in ("verilator", "c++", "make"))


def case(origin=3, kind="exception", cause=2, **words):
    inputs = {
        "pc": 0x80001000, "tval": 0, "mtvec": 0x4001, "stvec": 0x8001,
        "mstatus": 0xA0000180A if origin == 3 else 0xA00000082,
        "medeleg": 0, "mideleg": 0, "mie": 0, "pending": 0,
    }
    inputs.update(words)
    return {
        "origin_priv": origin, "kind": kind, "cause": cause,
        **{name: f"0x{value:016x}" for name, value in inputs.items()},
    }


class TrapReferenceTests(unittest.TestCase):
    def test_machine_exceptions_use_base_even_with_delegation(self):
        for mode in (0, 1):
            actual = reference.expected(case(mtvec=0x4000 | mode, medeleg=1 << 2))
            after = actual["after"]
            self.assertEqual(after["target"], "0000000000004000")
            self.assertEqual(after["priv"], 3)
            self.assertEqual(after["mstatus"], "0000000a00001882")
            self.assertEqual(after["mepc"], "0000000080001000")
            self.assertEqual(after["mcause"], "0000000000000002")
            self.assertEqual(after["sepc"], "0000000022220000")
            self.assertEqual(after["scause"], "0000000000005678")
            self.assertEqual(after["decode_cause"], 2)

    def test_delegated_ecalls_preserve_origin_and_machine_state(self):
        for origin, cause, status in (
            (0, 8, "0000000a000000a0"),
            (1, 9, "0000000a000001a0"),
        ):
            actual = reference.expected(case(origin, cause=cause, medeleg=1 << cause))
            after = actual["after"]
            self.assertEqual(after["target"], "0000000000008000")
            self.assertEqual(after["priv"], 1)
            self.assertEqual(after["mstatus"], status)
            self.assertEqual(after["sepc"], "0000000080001000")
            self.assertEqual(after["scause"], f"{cause:016x}")
            self.assertEqual(after["mepc"], "0000000011110000")
            self.assertEqual(after["mcause"], "0000000000001234")

    def test_interrupt_offsets_follow_enable_and_privilege_rules(self):
        for origin, cause, controls, target, bank in (
            (3, 7, {}, "000000000000401c", "m"),
            (0, 9, {"mideleg": 1 << 9, "mstatus": 0xA00000080}, "0000000000008024", "s"),
            (1, 9, {"mideleg": 1 << 9}, "0000000000008024", "s"),
        ):
            actual = reference.expected(case(origin, "interrupt", cause, mie=1 << cause, pending=1 << cause, **controls))
            self.assertEqual(actual["after"]["target"], target)
            self.assertEqual(actual["after"][bank + "cause"], f"{(1 << 63) | cause:016x}")
            self.assertEqual(actual["after"][bank + "epc"], "0000000080001000")
            self.assertEqual(actual["after"]["redirect"], 1)
            self.assertEqual(actual["after"]["flush"], 1)
        for origin, cause, controls in (
            (3, 7, {"mie": 0}),
            (3, 7, {"mie": 1 << 7, "mstatus": 0xA00001802}),
            (1, 9, {"mie": 1 << 9, "mideleg": 1 << 9, "mstatus": 0xA00000080}),
            (3, 9, {"mie": 1 << 9, "mideleg": 1 << 9}),
        ):
            actual = reference.expected(case(origin, "interrupt", cause, pending=1 << cause, **controls))
            self.assertEqual(actual["after"], actual["before"])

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
class TrapExecutionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-traps-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name)
        original = cls.root / "fixture"
        shutil.copytree(FIXTURE, original, ignore=shutil.ignore_patterns("__pycache__"))
        support = cls.root / "fursoy_runtime.py"
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", support)
        cls.out = cls.root / "first"
        process = subprocess.run(
            [sys.executable, str(original / "qualify.py"), "--out", str(cls.out)],
            cwd=ROOT, capture_output=True, text=True, timeout=660,
        )
        if process.returncode != 0:
            raise AssertionError(process.stdout + process.stderr)
        cls.report = json.loads((cls.out / "report.json").read_text())
        cls.candidates = {item["name"]: item for item in cls.report["candidates"]}
        shutil.rmtree(original)
        support.unlink()

    def test_vector_mutations_fail_only_the_selected_target(self):
        for name, kind in (("original", "exception"), ("vectors-sync", "exception"), ("no-interrupt-vector", "interrupt")):
            with self.subTest(candidate=name):
                candidate = self.candidates[name]
                self.assertEqual(candidate["outcome"], "fail")
                failures = [candidate["samples"][index] for index in candidate["mismatches"]]
                self.assertEqual({sample["input"]["kind"] for sample in failures}, {kind})
                self.assertEqual({sample["expected"]["after"]["priv"] for sample in failures}, {1, 3})
                self.assertEqual(
                    {(difference["phase"], difference["field"]) for sample in failures for difference in sample["differences"]},
                    {("after", "target")},
                )

    def test_corrected_traps_keep_state_and_interrupt_offsets(self):
        candidate = self.candidates["corrected"]
        self.assertEqual(candidate["sample_outcome"], "pass")
        self.assertEqual(candidate["outcome"], "unverified")
        self.assertEqual(candidate["formal_equivalence"], "not_checked")
        self.assertEqual(candidate["mismatches"], [])
        for sample in candidate["samples"]:
            inputs = sample["input"]
            before = sample["trace"][sample["observations"]["before"]]
            after = sample["trace"][sample["observations"]["after"]]
            if not after["redirect"]:
                for field in ("priv", "mstatus", "mepc", "mcause", "mtval", "sepc", "scause", "stval"):
                    self.assertEqual(after[field], before[field], (sample["case_id"], field))
                continue
            bank = "m" if after["priv"] == 3 else "s"
            vector = int(inputs[bank + "tvec"], 16)
            interrupt = inputs["kind"] == "interrupt"
            offset = 4 * inputs["cause"] if interrupt and vector & 3 == 1 else 0
            self.assertEqual(int(after["target"], 16), (vector & ~3) + offset)
            self.assertEqual(int(after[bank + "epc"], 16), int(inputs["pc"], 16))
            self.assertEqual(int(after[bank + "cause"], 16), inputs["cause"] | (interrupt << 63))
            self.assertEqual(after[bank + "tval"], "0000000000000000")
            if not interrupt:
                self.assertEqual(after["decode_exception"], 1)
                self.assertEqual(after["decode_cause"], inputs["cause"])

    def test_retained_replay_preserves_traces_without_original_inputs(self):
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

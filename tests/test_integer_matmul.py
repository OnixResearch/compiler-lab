"""Check matrix contribution coverage, resource bounds, native output, and retained replay."""

import copy
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "extensions"))
from integer_matmul import model, plans, qualify, reference

FIXTURE = ROOT / "extensions/integer_matmul"
COMPILER = shutil.which("clang")


def contract(m=1, n=1, k=2):
    return {"schema": 1, "profile": model.PROFILE, "m": m, "n": n, "k": k,
            "lda": k + 1, "ldb": n + 1, "ldc": n + 1, "input_alias": False}


class MatrixModelTests(unittest.TestCase):
    def test_wide_sum_wraps_and_preserves_output_padding(self):
        self.assertEqual(reference.expected(contract(), [0xffffffff, 0x80000000, 123],
                                            [0xffffffff, 789, 2, 456]), [1, 0xdeadbeef])

    def test_all_three_schedules_cover_rectangles_and_ragged_tails(self):
        for m, n, k in ((1, 1, 1), (2, 7, 3), (5, 7, 7), (16, 16, 16)):
            c = contract(m, n, k)
            for variant in plans.VARIANTS:
                with self.subTest(shape=(m, n, k), variant=variant):
                    result = model.check(c, plans.make_plan(c, variant))
                    self.assertEqual(result["outcome"], "valid")
                    self.assertEqual(result["contributions"], {str(i * c["ldc"] + j): [1] * k for i in range(m) for j in range(n)})

    def test_tiny_hand_counts_include_real_padding_and_live_accumulators(self):
        c = contract()
        scalar = model.check(c, plans.make_plan(c, "naive"))
        packed = model.check(c, plans.make_plan(c, "blocked", {"m": 2, "n": 2, "k": 2}))
        self.assertEqual((scalar["total_reads_bytes"], scalar["total_writes_bytes"], scalar["scratch_peak_bytes"]), (24, 12, 0))
        self.assertEqual((packed["total_reads_bytes"], packed["total_writes_bytes"], packed["scratch_peak_bytes"]), (36, 148, 128))
        self.assertEqual((packed["traffic"]["pack"]["reads_bytes"], packed["traffic"]["pack"]["writes_bytes"]), (8, 72))
        self.assertEqual((packed["traffic"]["compute"]["reads_bytes"], packed["traffic"]["compute"]["writes_bytes"]), (28, 76))

    def test_actual_schedule_mutations_fail_independent_checks(self):
        c = contract(5, 7, 7)
        for name, plan in plans.controls(c).items():
            with self.subTest(control=name):
                with self.assertRaises(model.ModelError) as caught:
                    model.check(c, plan)
                self.assertIn(caught.exception.outcome, ("invalid", "resource_refused"))

    def test_same_plan_crosses_capacity_and_traffic_boundaries(self):
        c = contract()
        plan = plans.make_plan(c, "blocked", {"m": 2, "n": 2, "k": 2})
        plan["budgets"].update(scratch_bytes=128, reads_bytes=36, writes_bytes=148)
        self.assertEqual(model.check(c, plan)["scratch_peak_bytes"], 128)
        for key in ("scratch_bytes", "reads_bytes", "writes_bytes"):
            changed = copy.deepcopy(plan)
            changed["budgets"][key] -= 1
            with self.subTest(budget=key), self.assertRaises(model.ModelError) as caught:
                model.check(c, changed)
            self.assertEqual(caught.exception.outcome, "resource_refused")

    def test_enumeration_exhaustion_differs_from_invalid_and_unsupported(self):
        c = contract()
        plan = plans.make_plan(c, "naive")
        for limits in ({"max_steps": 1}, {"max_nodes": 1}):
            with self.assertRaises(model.ModelError) as caught:
                model.check(c, plan, limits)
            self.assertEqual(caught.exception.outcome, "exhausted")
        malformed = copy.deepcopy(plan)
        malformed["program"][0]["body"][0]["step"] = 0
        with self.assertRaises(model.ModelError) as caught:
            model.check(c, malformed)
        self.assertEqual(caught.exception.outcome, "invalid")
        for changed in ({**c, "m": 0}, {**c, "input_alias": True}):
            with self.assertRaises(model.ModelError) as caught:
                model.check(changed, plan)
            self.assertEqual(caught.exception.outcome, "unsupported")

    def test_input_writes_and_uninitialized_accumulators_cannot_pass(self):
        c = contract()
        plan = plans.make_plan(c, "naive")
        initialization = plan["program"][0]["body"][0]["body"][0]["body"][0]
        initialization["dst"][0] = "A"
        with self.assertRaises(model.ModelError) as caught:
            model.check(c, plan)
        self.assertEqual(caught.exception.outcome, "invalid")
        plan = plans.make_plan(c, "naive")
        plan["program"][0]["body"][0]["body"][0]["body"].pop(0)
        with self.assertRaises(model.ModelError) as caught:
            model.check(c, plan)
        self.assertEqual(caught.exception.outcome, "invalid")


@unittest.skipUnless(COMPILER, "The native matrix compiler is absent.")
class MatrixNativeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-matmul-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name)
        cls.producer = cls.root / "producer/integer_matmul"
        shutil.copytree(FIXTURE, cls.producer, ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", cls.producer.parent / "fursoy_runtime.py")
        limits = {"max_nodes": 4096, "max_steps": 200000, "timeout_seconds": 30,
                  "retained_bytes": 16 * 1024 * 1024, "native_data_bytes": 16 * 1024 * 1024, "input_bytes": 1024 * 1024}
        request = qualify.default_request(limits, 2, 3)
        request["workloads"] = [item for item in request["workloads"] if item["id"] in ("tiny", "ragged-all-axes")]
        cls.request = cls.root / "request.json"
        cls.request.write_text(json.dumps(request))
        cls.fresh = cls.root / "fresh"
        process = subprocess.run([sys.executable, cls.producer / "qualify.py", "--request", cls.request,
                                  "--out", cls.fresh, "--cc", COMPILER], cwd=ROOT, capture_output=True, text=True, timeout=180)
        if process.returncode != 0:
            detail = (cls.fresh / "report.json").read_text() if (cls.fresh / "report.json").exists() else "No report."
            raise AssertionError(process.stdout + process.stderr + detail)
        cls.report = json.loads((cls.fresh / "report.json").read_text())
        shutil.rmtree(cls.producer.parent)

    def test_native_results_and_padding_match_the_frozen_tiny_case(self):
        self.assertEqual(self.report["outcome"], "pass")
        for row in self.report["rounds"]:
            if row["id"] == "tiny":
                output = (self.fresh / row["observation"]["output"]).read_bytes()
                self.assertEqual(struct.unpack("<II", output), (0x80000000, 0xdeadbeef))
        self.assertEqual({item["name"] for item in self.report["controls"] if item["detected"]}, set(plans.CONTROL_NAMES) | {"plan-substitution", "executable-substitution"})

    def test_reuse_repacks_changed_input_in_each_new_native_process(self):
        entry = next(item for item in self.report["entries"] if item["id"] == "tiny" and item["variant"] == "blocked")
        payload = list(struct.unpack("<IIIII", (self.fresh / entry["input"]).read_bytes()))
        payload[2] ^= 1
        changed = self.root / "changed-input.bin"
        changed.write_bytes(struct.pack("<IIIII", *payload))
        output = self.root / "changed-output.bin"
        process = subprocess.run([self.fresh / entry["executable"], "reused", changed, output, "1", "1"], capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(struct.unpack("<II", output.read_bytes()), (0x80000001, 0xdeadbeef))

    def test_retained_replay_needs_neither_producer_nor_prior_first_bundle(self):
        previous = self.fresh
        for name in ("replay", "replay-again"):
            out = self.root / name
            process = subprocess.run([sys.executable, previous / "inputs/integer_matmul/qualify.py", "--replay", previous,
                                      "--out", out], cwd=ROOT, capture_output=True, text=True, timeout=180)
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            for original, current in zip(self.report["entries"], report["entries"], strict=True):
                self.assertEqual(current["bindings"], original["bindings"])
                self.assertEqual(current["model"], original["model"])
                self.assertEqual(current["build_mode"], "retained")
            if previous != self.fresh:
                shutil.rmtree(previous)
            previous = out

    def test_substituted_retained_bytes_refuse_before_native_execution(self):
        previous = self.root / "substituted"
        shutil.copytree(self.fresh, previous)
        entry = self.report["entries"][0]
        binary = previous / entry["executable"]
        binary.write_bytes(binary.read_bytes() + b"substituted")
        out = self.root / "refused"
        process = subprocess.run([sys.executable, previous / "inputs/integer_matmul/qualify.py", "--replay", previous,
                                  "--out", out], cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "invalid")
        self.assertIn("digest differs", report["detail"])
        self.assertEqual(report["rounds"], [])

    def test_exhausted_controls_cannot_qualify_a_small_valid_workload(self):
        request = copy.deepcopy(self.report["request"])
        request["workloads"] = [request["workloads"][0]]
        request["limits"]["max_steps"] = 1000
        path = self.root / "exhausted-controls.request.json"
        path.write_text(json.dumps(request))
        out = self.root / "exhausted-controls"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", path,
                                  "--out", out, "--cc", COMPILER], cwd=ROOT, capture_output=True, text=True, timeout=180)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "exhausted")
        self.assertFalse(report["passed"])
        self.assertEqual(report["performance_decision"], "INCONCLUSIVE")
        controls = json.loads((out / "controls/schedule.json").read_text())["results"]
        self.assertTrue(any(item["outcome"] == "exhausted" for item in controls))
        self.assertTrue(all(not item["detected"] for item in controls if item["outcome"] == "exhausted"))

    def test_nonobject_plan_keeps_an_invalid_failure_report(self):
        request = copy.deepcopy(self.report["request"])
        request["workloads"][0]["plans"] = [None]
        path = self.root / "null-plan.request.json"
        path.write_text(json.dumps(request))
        out = self.root / "null-plan"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", path,
                                  "--out", out], cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "invalid")
        self.assertFalse(report["passed"])
        self.assertEqual(report["rounds"], [])


if __name__ == "__main__":
    unittest.main()

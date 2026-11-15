"""Check logical bytes, asynchronous lifetimes, alias epochs, and retained replay."""

import copy
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "extensions"))
from tensor_memory import checker, interpreter, profile, qualify

FIXTURE = ROOT / "extensions/tensor_memory"
CORPUS = json.loads((FIXTURE / "corpus.json").read_text())


def fixture(name):
    return copy.deepcopy(next(case for case in CORPUS["cases"] if case["id"] == name))


def execute_case(name, row):
    case = fixture(name)
    trace = interpreter.execute(case["graph"], case["plan"], row)
    checked = checker.check_trace(case["graph"], case["plan"], row, trace)
    return case, trace, checked


class TensorMemoryTests(unittest.TestCase):
    def test_immutable_graph_matches_hand_worked_wrapping_bytes(self):
        graph = fixture("sequential")["graph"]
        for row, expected in (([0, 0], 3), ([1, 127], 132), ([127, 255], 0), ([255, 0], 1)):
            with self.subTest(row=row):
                actual = checker.reference(graph, row)
                self.assertEqual(actual["outputs"], {"result_value": [expected]})
        self.assertEqual(checker.input_rows(graph), [[a, b] for a in (0, 1, 127, 255) for b in (0, 1, 127, 255)])

    def test_safe_sequential_and_asynchronous_orders_preserve_the_observer(self):
        for name in ("sequential", "async-left-first", "async-right-first", "safe-view-alias", "extended-lifetime-safe"):
            with self.subTest(name=name):
                _, trace, checked = execute_case(name, [255, 1])
                self.assertEqual(trace["outputs"], {"result_value": [2]})
                self.assertEqual(checked["outcome"], "safe")
                self.assertEqual(checked["violations"], [])
        case, trace, _ = execute_case("async-right-first", [1, 127])
        rebound = next(step for step in trace["steps"] if step["event"] == "bind_result")
        pool = next(slot for slot in rebound["slots"] if slot["id"] == "pool0")
        self.assertEqual((pool["owner"], pool["epoch"]), ("result", 2))
        analysis = checker.admit(case["graph"], case["plan"])
        self.assertEqual(set(analysis["consumers"]["input"]), {"left_task", "right_task"})

    def test_an_outstanding_reader_prevents_reuse_after_another_reader_finishes(self):
        _, trace, checked = execute_case("outstanding-reader-reuse", [1, 127])
        self.assertEqual(checked["outcome"], "counterexample")
        witness = next(item for item in checked["violations"] if item["kind"] == "early_reuse")
        self.assertEqual((witness["event"], witness["owner"], witness["slot"]), ("bind_result", "input", "pool0"))
        self.assertEqual([(item["node"], item["view"]) for item in witness["pending_readers"]], [("right_task", "x1")])
        self.assertEqual(trace["outputs"], {"result_value": [5]})
        self.assertEqual(checked["expected_outputs"], {"result_value": [132]})

    def test_a_view_alias_remains_stale_even_when_its_bytes_still_match(self):
        _, trace, checked = execute_case("view-alias-after-invalidation", [127, 255])
        self.assertEqual(trace["outputs"], checked["expected_outputs"])
        self.assertEqual(checked["outcome"], "counterexample")
        stale = [item for item in checked["violations"] if item["kind"] == "view_use_after_free"]
        self.assertTrue(any(item.get("view") == "x1_alias" for item in stale))

    def test_reset_preserves_stale_handles_and_rejects_active_readers(self):
        _, trace, checked = execute_case("reset-with-readers", [0, 0])
        self.assertEqual(trace["outputs"], checked["expected_outputs"])
        witness = next(item for item in checked["violations"] if item["kind"] == "reset_pending")
        self.assertEqual(set(witness["pending_nodes"]), {"left_task", "right_task"})
        self.assertEqual({item["view"] for item in witness["pending_readers"]}, {"x0", "x1"})
        self.assertIn("view_use_after_free", {item["kind"] for item in checked["violations"]})
        _, _, stale = execute_case("scheduler-reset-stale-view", [1, 255])
        self.assertEqual(stale["outcome"], "counterexample")
        self.assertIn("view_use_after_free", {item["kind"] for item in stale["violations"]})

    def test_an_allocation_extension_outlives_the_visible_graph_readers(self):
        _, _, safe = execute_case("extended-lifetime-safe", [1, 1])
        _, trace, bad = execute_case("allocation-extension-violation", [1, 1])
        self.assertEqual(safe["outcome"], "safe")
        self.assertEqual(trace["outputs"], {"result_value": [6]})
        self.assertEqual(bad["outcome"], "counterexample")
        self.assertIn("allocation_dependency", {item["kind"] for item in bad["violations"]})

    def test_event_stream_and_data_completion_errors_remain_semantic(self):
        for name, kind in (("cross-stream-completion", "cross_stream_completion"),
                           ("premature-event-signal", "event_order"),
                           ("unsignaled-cross-stream-wait", "event_order"),
                           ("missing-data-completion", "data_dependency"),
                           ("unobserved-output-invalidation", "view_use_after_free")):
            with self.subTest(name=name):
                _, _, checked = execute_case(name, [1, 127])
                self.assertEqual(checked["outcome"], "counterexample")
                self.assertIn(kind, {item["kind"] for item in checked["violations"]})

    def test_false_late_evidence_cannot_hide_behind_an_earlier_counterexample(self):
        case, original, _ = execute_case("outstanding-reader-reuse", [1, 127])
        for kind in ("changed-late-byte", "boolean-epoch", "changed-observer"):
            changed = copy.deepcopy(original)
            if kind == "changed-late-byte":
                changed["steps"][-1]["slots"][0]["data"][0] ^= 1
            elif kind == "boolean-epoch":
                changed["steps"][0]["slots"][0]["epoch"] = True
            else:
                changed["outputs"] = {"x0": [1]}
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                checker.check_trace(case["graph"], case["plan"], [1, 127], changed)
            self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "trace"))

    def test_bad_graphs_do_not_receive_pure_or_unbounded_semantics(self):
        original = fixture("sequential")
        for kind, outcome in (("unknown-operation", "unsupported"), ("view-range", "invalid"),
                              ("boolean-argument", "invalid"), ("graph-cycle", "invalid")):
            graph = copy.deepcopy(original["graph"])
            if kind == "unknown-operation":
                graph["nodes"][0]["op"] = "device_io"
            elif kind == "view-range":
                graph["views"][0]["offset"] = 3
            elif kind == "boolean-argument":
                graph["nodes"][0]["argument"] = True
            else:
                graph["nodes"][0]["inputs"] = ["result_value"]
            plan = copy.deepcopy(original["plan"])
            plan["graph_sha256"] = profile.identity(graph)
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                checker.admit(graph, plan)
            self.assertEqual(caught.exception.outcome, outcome)

    def test_finite_population_work_and_trace_limits_remain_exhausted(self):
        case = fixture("sequential")
        with self.assertRaises(profile.Problem) as caught:
            checker.input_rows(case["graph"], profile.Budget({"max_input_rows": 1}))
        self.assertEqual(caught.exception.outcome, "exhausted")
        with self.assertRaises(profile.Problem) as caught:
            checker.admit(case["graph"], case["plan"], profile.Budget({"max_steps": 1}))
        self.assertEqual(caught.exception.outcome, "exhausted")
        with self.assertRaises(profile.Problem) as caught:
            interpreter.execute(case["graph"], case["plan"], [0, 0], profile.Budget({"max_trace_bytes": 1}))
        self.assertEqual(caught.exception.outcome, "exhausted")

    def test_physical_structure_limits_report_exhaustion(self):
        case = fixture("sequential")
        limits = (("max_owners", 3), ("max_views", 4), ("max_nodes", 2),
                  ("max_events", len(case["plan"]["events"]) - 1), ("max_cells", 1), ("max_cells", 4))
        for name, bound in limits:
            with self.subTest(name=name, bound=bound), self.assertRaises(profile.Problem) as caught:
                interpreter.execute(case["graph"], case["plan"], [0, 0], profile.Budget({name: bound}))
            self.assertEqual(caught.exception.outcome, "exhausted")
        plan = copy.deepcopy(case["plan"])
        plan["slots"].append({"id": "spare", "cells": 4})
        with self.assertRaises(profile.Problem) as caught:
            interpreter.execute(case["graph"], plan, [0, 0], profile.Budget({"max_cells": 6}))
        self.assertEqual(caught.exception.outcome, "exhausted")

    def test_bad_physical_shapes_remain_invalid(self):
        for kind in ("empty-owners", "empty-node-inputs", "too-many-node-inputs", "bad-dependency-edge"):
            case = fixture("sequential")
            if kind == "empty-owners":
                case["graph"]["owners"] = []
            elif kind == "empty-node-inputs":
                case["graph"]["nodes"][0]["inputs"] = []
            elif kind == "too-many-node-inputs":
                case["graph"]["nodes"][0]["inputs"] = ["x0"] * 3
            else:
                case["plan"]["happens_before"] = [[case["plan"]["events"][0]["id"]] * 3]
            case["plan"]["graph_sha256"] = profile.identity(case["graph"])
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                interpreter.execute(case["graph"], case["plan"], [0, 0])
            self.assertEqual(caught.exception.outcome, "invalid")


@unittest.skipUnless(os.name == "posix", "The timed physical model needs POSIX.")
class RetainedTensorMemoryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-tensor-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name).resolve()
        producer = cls.root / "producer/tensor_memory"
        shutil.copytree(FIXTURE, producer, ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", producer.parent / "fursoy_runtime.py")
        cls.fresh = cls.root / "fresh"
        process = subprocess.run([sys.executable, producer / "qualify.py", "--out", cls.fresh],
                                 cwd=ROOT, capture_output=True, text=True, timeout=120)
        if process.returncode != 0:
            raise AssertionError(process.stdout + process.stderr + (cls.fresh / "report.json").read_text())
        cls.report = json.loads((cls.fresh / "report.json").read_text())
        shutil.rmtree(producer.parent)

    def request_run(self, name, request):
        source = self.root / (name + ".json")
        source.write_text(json.dumps(request))
        out = self.root / name
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=60)
        return process, json.loads((out / "report.json").read_text()), out

    def test_cli_retains_every_frozen_case_and_each_finite_input_row(self):
        self.assertEqual((self.report["outcome"], self.report["decision"]), ("pass", "GO"))
        self.assertEqual((self.report["requested_cases"], self.report["matched_cases"], self.report["incomplete_cases"]), (15, 15, 0))
        self.assertEqual(sum(case["outcome"] == "safe" for case in self.report["cases"]), 5)
        self.assertEqual(sum(case["outcome"] == "counterexample" for case in self.report["cases"]), 10)
        for case in self.report["cases"]:
            self.assertEqual(case["checked_rows"], 16)
        self.assertTrue(all(control["matched"] for control in self.report["controls"]))
        self.assertEqual(self.report["actual_ggml_execution"]["outcome"], "unavailable")
        self.assertEqual(self.report["source_correspondence"]["outcome"], "unverified")

    def test_retained_replay_preserves_safe_results_and_concrete_counterexamples(self):
        previous = self.root / "replay-input"
        shutil.copytree(self.fresh, previous)
        for name in ("replay", "replay-again"):
            out = self.root / name
            process = subprocess.run([sys.executable, previous / "inputs/tensor_memory/qualify.py",
                                      "--replay", previous, "--out", out],
                                     cwd=ROOT, capture_output=True, text=True, timeout=120)
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual(report["matched_cases"], 15)
            for first, current in zip(self.report["cases"], report["cases"], strict=True):
                self.assertEqual((current["outcome"], current["violation_kinds"]), (first["outcome"], first["violation_kinds"]))
                for artifact in ("traces", "validation"):
                    wanted = json.loads((self.fresh / first["artifacts"][artifact]).read_text())
                    actual = json.loads((out / current["artifacts"][artifact]).read_text())
                    self.assertEqual(actual, wanted)
            shutil.rmtree(previous)
            previous = out

    def test_substituted_graph_plan_and_checker_refuse_before_model_execution(self):
        for kind in ("graph", "plan", "checker"):
            previous = self.root / ("substituted-" + kind)
            shutil.copytree(self.fresh, previous)
            relative = ("inputs/tensor_memory/checker.py" if kind == "checker"
                        else self.report["cases"][0]["artifacts"][kind])
            path = previous / relative
            path.write_bytes(path.read_bytes() + b"\n")
            out = self.root / (kind + "-refused")
            process = subprocess.run([sys.executable, previous / "inputs/tensor_memory/qualify.py",
                                      "--replay", previous, "--out", out],
                                     cwd=ROOT, capture_output=True, text=True, timeout=30)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual((report["outcome"], report["stage"]), ("invalid", "binding"))
            self.assertEqual(report["cases"], [])

    def test_quota_exhaustion_preserves_the_unexecuted_case_population(self):
        request = copy.deepcopy(self.report["request"])
        request["cases"] = request["cases"][:1]
        request["limits"]["max_files"] = 2
        process, report, out = self.request_run("file-exhausted", request)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
        self.assertEqual((report["requested_cases"], report["matched_cases"], report["incomplete_cases"]), (1, 0, 1))
        self.assertEqual(report["requested_case_ids"], [request["cases"][0]["id"]])
        self.assertLessEqual(sum(path.is_file() for path in out.rglob("*")), 2)

    def test_input_and_storage_byte_limits_stop_without_a_safe_result(self):
        for field, bound in (("input_bytes", 1), ("retained_bytes", 65536)):
            request = copy.deepcopy(self.report["request"])
            request["cases"] = request["cases"][:1]
            request["limits"][field] = bound
            process, report, out = self.request_run(field + "-exhausted", request)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
            self.assertEqual(report["incomplete_cases"], 1)
            if field == "retained_bytes":
                self.assertLessEqual(sum(path.stat().st_size for path in out.rglob("*") if path.is_file()), bound)

    def test_an_exact_input_byte_boundary_remains_replayable(self):
        request = copy.deepcopy(self.report["request"])
        request["cases"] = request["cases"][:1]
        for _ in range(3):
            request["limits"]["input_bytes"] = len(json.dumps(request, separators=(",", ":")).encode())
        source = self.root / "exact-input.json"
        source.write_text(json.dumps(request, separators=(",", ":")))
        previous = self.root / "exact-input-fresh"
        fresh = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", previous],
                               cwd=ROOT, capture_output=True, text=True, timeout=60)
        self.assertEqual(fresh.returncode, 0, fresh.stdout + fresh.stderr)
        out = self.root / "exact-input-replay"
        replay = subprocess.run([sys.executable, previous / "inputs/tensor_memory/qualify.py",
                                 "--replay", previous, "--out", out],
                                cwd=ROOT, capture_output=True, text=True, timeout=60)
        self.assertEqual(replay.returncode, 0, replay.stdout + replay.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("pass", "GO"))

    def test_worker_file_allowance_retains_a_complete_exhaustion_receipt(self):
        case = fixture("sequential")
        request = {"schema": 1, "profile": profile.PROFILE, "graph": case["graph"], "plan": case["plan"],
                   "rows": checker.input_rows(case["graph"]), "limits": profile.DEFAULT_LIMITS}
        source = self.root / "worker-request.json"
        source.write_text(json.dumps(request))
        result = self.root / "worker-result.json"
        launch_error = self.root / "launch-error.json"
        command = [sys.executable, "-I", "-B", "-c", qualify.WRAPPER, "4096", str(launch_error),
                   sys.executable, "-I", "-B", str(FIXTURE / "qualify.py"),
                   "--worker", str(source), str(result), "4096"]
        process = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, timeout=60)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        record = json.loads(result.read_text())
        self.assertEqual((record["outcome"], record["stage"]), ("exhausted", "storage"))
        self.assertIsNone(record["observations"])
        self.assertLessEqual(result.stat().st_size, 4096)

    def test_worker_exhaustion_retains_each_complete_input_row(self):
        case = fixture("sequential")
        budget = profile.Budget()
        first = interpreter.execute(case["graph"], case["plan"], [0, 0], budget)
        for name, bound in (("max_steps", budget.steps + 1), ("max_trace_bytes", budget.trace_bytes + 1)):
            limits = {**profile.DEFAULT_LIMITS, name: bound}
            request = {"schema": 1, "profile": profile.PROFILE, "graph": case["graph"], "plan": case["plan"],
                       "rows": [[0, 0], [1, 127]], "limits": limits}
            source = self.root / (name + "-worker-request.json")
            source.write_text(json.dumps(request))
            result = self.root / (name + "-worker-result.json")
            process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--worker", source, result, "1048576"],
                                     cwd=ROOT, capture_output=True, text=True, timeout=60)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            record = json.loads(result.read_text())
            self.assertEqual((record["outcome"], record["stage"]), ("exhausted", "execution"))
            self.assertEqual(record["observations"], [first])


if __name__ == "__main__":
    unittest.main()

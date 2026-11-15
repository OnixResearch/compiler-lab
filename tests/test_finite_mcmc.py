"""Check exact conditionals, phase invariants, versioned execution, and retained replay."""

import copy
from fractions import Fraction
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "extensions"))
from finite_mcmc import oracle, profile, program, qualify

FIXTURE = ROOT / "extensions/finite_mcmc"
CORPUS = json.loads((FIXTURE / "corpus.json").read_text())


def model(index=0):
    return copy.deepcopy(CORPUS["models"][index]["model"])


def artifacts(value, phases=None):
    reference = oracle.enumerate_model(value)
    ir = program.compile_program(value)
    plan = program.make_plan(value, phases)
    return reference, ir, plan


class ExactSamplerTests(unittest.TestCase):
    def test_original_tables_have_the_hand_worked_joint_and_conditionals(self):
        result = oracle.enumerate_model(model())
        self.assertEqual(result["states"], [[0, 0], [0, 1], [0, 2], [1, 0], [1, 1], [1, 2]])
        self.assertEqual(result["target"], [Fraction(value, 345) for value in (6, 16, 28, 90, 30, 175)])
        self.assertEqual(result["conditionals"]["a"][:3], [
            [Fraction(1, 16), Fraction(15, 16)],
            [Fraction(8, 23), Fraction(15, 23)],
            [Fraction(4, 29), Fraction(25, 29)],
        ])
        self.assertEqual(result["conditionals"]["b"][3], [Fraction(18, 59), Fraction(6, 59), Fraction(35, 59)])

    def test_evidence_changes_the_exact_population_without_a_silent_constraint_rule(self):
        result = oracle.enumerate_model(model(2))
        self.assertEqual(result["states"], [[0, 0, 1], [0, 1, 1], [1, 0, 1], [1, 1, 1]])
        self.assertEqual(result["target"], [Fraction(value, 104) for value in (4, 63, 10, 27)])
        self.assertEqual(set(result["conditionals"]), {"x", "y"})
        changed = model()
        changed["factors"][0]["table"][0] = [0, 1]
        with self.assertRaises(profile.Problem) as caught:
            oracle.enumerate_model(changed)
        self.assertEqual(caught.exception.outcome, "unsupported")

    def test_phase_stationarity_does_not_demand_full_state_reachability(self):
        value = model()
        reference, ir, plan = artifacts(value, [["a"], ["b"]])
        matrices = program.build_transitions(value, ir, plan, reference["states"])
        result = oracle.check_transition(reference["target"], matrices["phases"][0])
        self.assertTrue(result["stationarity"]["passed"])
        self.assertFalse(result["reachability"]["strongly_connected"])
        self.assertEqual(matrices["phases"][0][0][1], 0)
        self.assertEqual(matrices["phases"][0][0][3], Fraction(15, 16))

    def test_stationary_nonreversible_sweeps_and_reordered_scans_remain_valid(self):
        value = model()
        reference, ir, forward = artifacts(value, [["a"], ["b"]])
        reverse = program.make_plan(value, [["b"], ["a"]])
        first = program.build_transitions(value, ir, forward, reference["states"])["sweep"]
        second = program.build_transitions(value, ir, reverse, reference["states"])["sweep"]
        self.assertEqual(first[0][1], Fraction(1, 50))
        self.assertEqual(second[0][1], Fraction(64, 575))
        checked = oracle.check_transition(reference["target"], first)
        self.assertTrue(checked["stationarity"]["passed"])
        self.assertTrue(checked["reachability"]["passed"])
        self.assertTrue(checked["aperiodicity"]["passed"])
        self.assertFalse(checked["detailed_balance"]["holds"])
        witness = checked["detailed_balance"]["witness"]
        self.assertEqual((witness["source"], witness["destination"]), (0, 1))
        self.assertEqual((witness["forward_mass"], witness["backward_mass"]), (Fraction(1, 2875), Fraction(128, 66125)))
        self.assertTrue(oracle.check_transition(reference["target"], second)["stationarity"]["passed"])

    def test_independent_set_updates_use_a_snapshot_product(self):
        value = model(1)
        reference, ir, plan = artifacts(value, [["x", "z"], ["y"]])
        result = program.check_program(value, ir, reference)
        self.assertEqual(result["conditionals_checked"], 24)
        matrices = program.build_transitions(value, ir, plan, reference["states"])
        self.assertEqual(matrices["phases"][0][0][5], Fraction(10, 91))
        self.assertEqual(matrices["phases"][0][0][1], Fraction(4, 91))
        self.assertTrue(oracle.check_transition(reference["target"], matrices["sweep"])["stationarity"]["passed"])

    def test_normalization_cannot_replace_the_stationarity_obligation(self):
        matrix = [[Fraction(3, 4), Fraction(1, 4)], [Fraction(1, 2), Fraction(1, 2)]]
        self.assertEqual([sum(row) for row in matrix], [1, 1])
        with self.assertRaises(profile.Problem) as caught:
            oracle.check_transition([Fraction(1, 2), Fraction(1, 2)], matrix)
        self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "stationarity"))

    def test_wrong_scope_index_factor_and_domain_cannot_supply_a_conditional(self):
        value = model()
        reference, original, _ = artifacts(value)
        for kind in ("scope", "index", "factor", "domain"):
            changed = copy.deepcopy(original)
            update = changed["updates"][0]
            term = next(item for item in update["expression"]["terms"] if len(item["scope"]) == 2)
            if kind == "scope":
                term["scope"].reverse()
            elif kind == "index":
                term["strides"][0] += 1
            elif kind == "factor":
                update["expression"]["terms"].remove(term)
            else:
                update["domain"].reverse()
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                program.check_program(value, changed, reference)
            self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "program"))

    def test_stale_cache_and_early_commit_refuse_actual_interpretation(self):
        value = model()
        _, ir, original = artifacts(value, [["a"], ["b"]])
        for kind in ("stale", "commit", "missing"):
            changed = copy.deepcopy(original)
            if kind == "stale":
                changed["phases"][1]["operations"][0]["reads"] = []
            elif kind == "commit":
                changed["phases"][0]["operations"].insert(1, changed["phases"][0]["operations"].pop())
            else:
                changed["phases"].pop()
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                program.interpret(value, ir, changed, 7, 3)
            self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "plan"))

    def test_topology_plan_reuse_needs_new_parameter_specific_evidence(self):
        original = model()
        _, old_ir, old_plan = artifacts(original)
        changed = copy.deepcopy(original)
        changed["factors"][0]["table"][0][0] += 1
        self.assertEqual(profile.topology_identity(changed), profile.topology_identity(original))
        self.assertNotEqual(profile.model_identity(changed), profile.model_identity(original))
        reference = oracle.enumerate_model(changed)
        with self.assertRaises(profile.Problem) as caught:
            program.check_program(changed, old_ir, reference)
        self.assertEqual(caught.exception.outcome, "fail")
        fresh_ir = program.compile_program(changed)
        self.assertEqual(program.check_plan(changed, fresh_ir, old_plan)["status"], "pass")
        matrices = program.build_transitions(changed, fresh_ir, old_plan, reference["states"])
        self.assertTrue(oracle.check_transition(reference["target"], matrices["sweep"])["stationarity"]["passed"])
        topology = copy.deepcopy(changed)
        topology["factors"][-1]["scope"].reverse()
        with self.assertRaises(profile.Problem) as caught:
            program.check_plan(topology, program.compile_program(topology), old_plan)
        self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "plan"))

    def test_worker_executes_after_the_original_producer_disappears(self):
        value = model()
        reference, ir, plan = artifacts(value)
        with tempfile.TemporaryDirectory(prefix="compiler-lab-mcmc-worker-") as directory:
            base = Path(directory).resolve()
            producer = base / "producer/finite_mcmc"
            shutil.copytree(FIXTURE, producer, ignore=shutil.ignore_patterns("__pycache__"))
            shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", producer.parent / "fursoy_runtime.py")
            out = base / "retained"
            out.mkdir()
            storage = qualify.Storage(out, profile.DEFAULT_LIMITS)
            with patch.object(qualify, "ROOT", producer):
                qualify.retain_checker(storage)
                tool = qualify.identify_python(sys.executable, storage, 30)
                request = storage.save("worker-request.json", {
                    "schema": 1, "profile": profile.PROFILE, "model": value, "ir": ir, "plan": plan,
                    "seed": 7, "sweeps": 1, "initial": None, "limits": profile.DEFAULT_LIMITS,
                })
                shutil.rmtree(producer.parent)
                process, observed = qualify.bounded_worker(
                    storage, tool, request, out / "worker-result.json", "worker", profile.DEFAULT_LIMITS)
            self.assertEqual((process["status"], process["exit_code"]), ("success", 0))
            self.assertEqual(observed["trace"][0]["conditionals"]["a"], [[1, 16], [15, 16]])
            checked = qualify.check_trace(value, plan, reference, observed, 7, 1, None, profile.DEFAULT_LIMITS)
            self.assertEqual((checked["outcome"], checked["phases"], checked["draws"]), ("pass", 2, 2))

    def test_replay_refuses_oversized_bytes_before_a_digest_mismatch(self):
        with tempfile.TemporaryDirectory(prefix="compiler-lab-mcmc-binding-") as directory:
            bundle = Path(directory).resolve()
            (bundle / "oversized.bin").write_bytes(b"x" * 65537)
            (bundle / "bundle.json").write_text(json.dumps({
                "schema": 1, "profile": profile.PROFILE,
                "files": [{"path": "oversized.bin", "sha256": "0" * 64}],
            }))
            limits = profile.validate_limits({"retained_bytes": 65536})
            with self.assertRaises(profile.Problem) as caught:
                qualify.verify_bundle(bundle, limits)
            self.assertEqual(caught.exception.outcome, "exhausted")

    def test_exact_state_arithmetic_and_matrix_exhaustion_remain_distinct(self):
        value = model()
        for limits in ({"max_states": 1}, {"max_fraction_bits": 3}, {"max_steps": 1}):
            with self.subTest(limits=limits), self.assertRaises(profile.Problem) as caught:
                oracle.enumerate_model(value, profile.Budget(limits))
            self.assertEqual(caught.exception.outcome, "exhausted")
        reference, ir, plan = artifacts(value)
        with self.assertRaises(profile.Problem) as caught:
            program.build_transitions(value, ir, plan, reference["states"], profile.Budget({"max_matrix_cells": 1}))
        self.assertEqual(caught.exception.outcome, "exhausted")
        value["numeric_profile"] = "float-v1"
        with self.assertRaises(profile.Problem) as caught:
            oracle.enumerate_model(value)
        self.assertEqual(caught.exception.outcome, "unsupported")


@unittest.skipUnless(os.name == "posix", "The timed reference process needs POSIX.")
class RetainedSamplerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-mcmc-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.root = Path(cls.directory.name)
        cls.producer = cls.root / "producer/finite_mcmc"
        shutil.copytree(FIXTURE, cls.producer, ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copyfile(ROOT / "extensions/fursoy_runtime.py", cls.producer.parent / "fursoy_runtime.py")
        cls.request = qualify.default_request(profile.DEFAULT_LIMITS, sweeps=3)
        source = cls.root / "request.json"
        source.write_text(json.dumps(cls.request))
        cls.fresh = cls.root / "fresh"
        process = subprocess.run([sys.executable, cls.producer / "qualify.py", "--request", source, "--out", cls.fresh],
                                 cwd=ROOT, capture_output=True, text=True, timeout=120)
        if process.returncode != 0:
            detail = (cls.fresh / "report.json").read_text() if (cls.fresh / "report.json").is_file() else "No report."
            raise AssertionError(process.stdout + process.stderr + detail)
        cls.report = json.loads((cls.fresh / "report.json").read_text())
        shutil.rmtree(cls.producer.parent)

    def test_cli_qualifies_every_declared_model_and_retains_exact_execution(self):
        self.assertEqual((self.report["outcome"], self.report["decision"]), ("pass", "GO"))
        self.assertEqual((self.report["requested_cases"], self.report["passed_cases"], self.report["incomplete_cases"]), (6, 6, 0))
        self.assertEqual([case["states"] for case in self.report["cases"]], [6, 6, 8, 8, 4, 4])
        self.assertTrue(all(control["matched"] for control in self.report["controls"]))
        self.assertEqual(self.report["compiled_execution"]["outcome"], "unavailable")
        case = self.report["cases"][0]
        trace = json.loads((self.fresh / case["artifacts"]["trace"]).read_text())
        first = trace["trace"][0]
        self.assertEqual(first["conditionals"]["a"], [[1, 16], [15, 16]])
        self.assertEqual(first["source_versions"], {"a": 0, "b": 0})
        self.assertEqual(first["commit_effects"][0]["version_after"], 1)

    def test_identical_retained_schedule_and_rng_reproduce_without_the_producer(self):
        previous = self.root / "replay-seed"
        shutil.copytree(self.fresh, previous)
        for name in ("replay", "replay-again"):
            out = self.root / name
            process = subprocess.run([sys.executable, previous / "inputs/finite_mcmc/qualify.py", "--replay", previous, "--out", out],
                                     cwd=ROOT, capture_output=True, text=True, timeout=120)
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            for first, current in zip(self.report["cases"], report["cases"], strict=True):
                self.assertEqual(current["outcome"], "pass")
                self.assertEqual(current["model_sha256"], first["model_sha256"])
                self.assertEqual(current["plan_sha256"], first["plan_sha256"])
                wanted = json.loads((self.fresh / first["artifacts"]["trace"]).read_text())
                observed = json.loads((out / current["artifacts"]["trace"]).read_text())
                self.assertEqual(observed, wanted)
            shutil.rmtree(previous)
            previous = out

    def test_substituted_model_bytes_refuse_before_reference_execution(self):
        previous = self.root / "substituted"
        shutil.copytree(self.fresh, previous)
        path = previous / self.report["cases"][0]["artifacts"]["model"]
        path.write_bytes(path.read_bytes() + b"\n")
        out = self.root / "substitution-refused"
        process = subprocess.run([sys.executable, previous / "inputs/finite_mcmc/qualify.py", "--replay", previous, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual(report["outcome"], "invalid")
        self.assertEqual(report["stage"], "binding")
        self.assertEqual(report["cases"], [])

    def test_runtime_consumer_rejects_a_missing_commit_and_a_changed_random_result(self):
        case = self.report["cases"][0]
        original = json.loads((self.fresh / case["artifacts"]["trace"]).read_text())
        plan = json.loads((self.fresh / case["artifacts"]["plan"]).read_text())
        value = self.request["cases"][0]["model"]
        reference = oracle.enumerate_model(value)
        for kind in ("missing-phase", "changed-random-choice"):
            changed = copy.deepcopy(original)
            if kind == "missing-phase":
                changed["trace"].pop()
            else:
                changed["trace"][0]["random_mapping"]["a"]["accepted_integer"] += 1
            with self.subTest(kind=kind), self.assertRaises(profile.Problem) as caught:
                qualify.check_trace(value, plan, reference, changed, case["seed"], case["sweeps"], None, profile.DEFAULT_LIMITS)
            self.assertEqual((caught.exception.outcome, caught.exception.stage), ("fail", "execution"))

    def test_declared_input_bytes_stop_before_reference_execution(self):
        request = copy.deepcopy(self.request)
        request["limits"]["input_bytes"] = 1
        source = self.root / "input-byte-limit.json"
        source.write_text(json.dumps(request))
        out = self.root / "input-byte-exhausted"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
        self.assertEqual(report["cases"], [])

    def test_a_supplied_plan_cannot_replace_the_declared_phase_order(self):
        request = copy.deepcopy(self.request)
        request["cases"] = request["cases"][:1]
        reverse = self.report["cases"][1]
        request["cases"][0]["plan"] = json.loads((self.fresh / reverse["artifacts"]["plan"]).read_text())
        source = self.root / "changed-phase-order.json"
        source.write_text(json.dumps(request))
        out = self.root / "phase-order-refused"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("fail", "NO-GO"))
        self.assertEqual(report["cases"][0]["stage"], "plan")
        self.assertNotIn("process", report["cases"][0])

    def test_control_exhaustion_preserves_prior_rejections(self):
        request = copy.deepcopy(self.request)
        request["limits"]["max_matrix_cells"] = 1
        source = self.root / "control-matrix-limit.json"
        source.write_text(json.dumps(request))
        out = self.root / "control-matrix-exhausted"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
        controls = {item["name"]: item for item in report["controls"]}
        self.assertEqual(controls["wrong-factor-index"]["outcome"], "fail")
        self.assertEqual(controls["changed-numeric-profile"]["outcome"], "unsupported")
        self.assertEqual(controls["topology-plan-reuse-with-new-evidence"]["outcome"], "exhausted")
        self.assertFalse(controls["topology-plan-reuse-with-new-evidence"]["matched"])
        self.assertEqual(json.loads((out / "controls/results.json").read_text()), report["controls"])

    def test_worker_output_exhaustion_keeps_a_complete_failure_record(self):
        request = copy.deepcopy(self.request)
        request["cases"] = request["cases"][:1]
        request["sweeps"] = 16
        request["limits"]["retained_bytes"] = 262144
        source = self.root / "worker-byte-limit.json"
        source.write_text(json.dumps(request))
        out = self.root / "worker-byte-exhausted"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        case = report["cases"][0]
        self.assertEqual((case["outcome"], case["stage"]), ("exhausted", "storage"))
        result = json.loads((out / "cases" / case["id"] / "interpreter-result.json").read_text())
        self.assertEqual(result["outcome"], "exhausted")
        self.assertIsNone(result["observation"])

    def test_a_request_at_its_exact_input_byte_limit_remains_replayable(self):
        request = copy.deepcopy(self.request)
        request["cases"] = request["cases"][:1]
        for _ in range(3):
            raw = json.dumps(request, separators=(",", ":")).encode()
            request["limits"]["input_bytes"] = len(raw)
        source = self.root / "exact-input-limit.json"
        source.write_text(json.dumps(request, separators=(",", ":")))
        previous = self.root / "exact-input-fresh"
        fresh = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", previous],
                               cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(fresh.returncode, 0, fresh.stdout + fresh.stderr)
        out = self.root / "exact-input-replay"
        replay = subprocess.run([sys.executable, previous / "inputs/finite_mcmc/qualify.py",
                                 "--replay", previous, "--out", out],
                                cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(replay.returncode, 0, replay.stdout + replay.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("pass", "GO"))

    def test_phase_operation_exhaustion_cannot_report_a_semantic_failure(self):
        request = copy.deepcopy(self.request)
        request["limits"]["max_trace_steps"] = 2
        source = self.root / "phase-operation-limit.json"
        source.write_text(json.dumps(request))
        out = self.root / "phase-operation-exhausted"
        process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                 cwd=ROOT, capture_output=True, text=True, timeout=30)
        self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
        report = json.loads((out / "report.json").read_text())
        self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
        self.assertEqual(report["failed_cases"], 0)
        self.assertEqual(report["incomplete_cases"], len(request["cases"]))

    def test_impossible_receipt_budgets_do_not_admit_reference_execution(self):
        for field in ("retained_bytes", "max_files"):
            request = copy.deepcopy(self.request)
            request["limits"][field] = 1
            source = self.root / (field + ".json")
            source.write_text(json.dumps(request))
            out = self.root / (field + "-invalid")
            process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                     cwd=ROOT, capture_output=True, text=True, timeout=30)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual((report["outcome"], report["decision"]), ("invalid", "INCONCLUSIVE"))
            self.assertEqual(report["cases"], [])

    def test_supported_receipt_limits_include_the_final_report_and_inventory(self):
        for field, bound in (("retained_bytes", 65536), ("max_files", 2)):
            request = copy.deepcopy(self.request)
            request["limits"][field] = bound
            source = self.root / (field + "-bounded.json")
            source.write_text(json.dumps(request))
            out = self.root / (field + "-bounded")
            process = subprocess.run([sys.executable, FIXTURE / "qualify.py", "--request", source, "--out", out],
                                     cwd=ROOT, capture_output=True, text=True, timeout=30)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = json.loads((out / "report.json").read_text())
            self.assertEqual((report["outcome"], report["decision"]), ("exhausted", "INCONCLUSIVE"))
            files = [path for path in out.rglob("*") if path.is_file()]
            actual = sum(path.stat().st_size for path in files) if field == "retained_bytes" else len(files)
            self.assertLessEqual(actual, bound)


if __name__ == "__main__":
    unittest.main()

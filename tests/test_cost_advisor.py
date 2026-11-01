"""Check repeated-call cost units and recommendation boundaries."""

from copy import deepcopy
from fractions import Fraction
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "extensions/cost_advisor/consume.py"
SPEC = importlib.util.spec_from_file_location("cost_advisor", SCRIPT)
advisor = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(advisor)


def report(count=4, policy="retained_instance", compilation=(100, 20), rates=(2, 10), cache="warm"):
    result = {
        "schema": 1, "kind": "compiler-lab-benchmark", "outcome": "pass",
        "commit": "source", "dirty": False, "binary_blake3": "binary",
        "dependency_lock_blake3": "lock", "debug_assertions": False,
        "host": {"os": "linux", "architecture": "x86_64", "cpu": "test CPU",
                 "logical_cpus": 4, "os_version": "test OS"},
        "configuration": {"samples": 2, "warmup": 1, "wasm_invocations": count,
                          "wasm_instance_policy": policy, "codegen": {}, "cache": [cache]},
        "identities": {"wasmtime": {"version": "1"}, "cranelift": {"version": "1"},
                       "cargo-lock": {"blake3": "lock"}},
        "rows": [],
    }
    for backend, fixed, rate in zip(("wasm-cranelift", "wasm-winch"), compilation, rates):
        workload = {
            "schema": 1, "invocation_unit": "one generated(i64,i64) call", "invocations": count,
            "input_pairs": 2,
            "input_traversal": "Cycle case.inputs in order, starting at index zero per sample",
            "module_lifetime": "One new compiled module per sample",
            "engine_lifetime": ("One new engine per sample" if cache == "cold" else
                                "One engine per worker, shared by warm-up and measured samples"),
            "instance_policy": policy, "source_blake3": "wasm-source",
        }
        row = {"key": backend, "group": "compiler", "backend": backend, "seed": 1, "size": 3,
               "cache": cache, "cache_boundary": "test boundary", "unit": "wasm_function_invocation",
               "case_blake3": "case-and-inputs", "outcome": "pass", "repeated_workload": workload,
               "samples": []}
        for index in range(3):
            preparation = 10 if index == 0 or cache == "cold" else 0
            instances = 1 if policy == "retained_instance" else count
            instantiation = instances * 3
            sample = {"index": index, "warmup": index == 0, "operations": count,
                      "compilation_ns": fixed, "setup_ns": preparation + instantiation,
                      "execution_ns": count * rate, "evidence_ns": count,
                      "total_ns": fixed + preparation + instantiation + count * (rate + 1),
                      "phase_resolution_ns": 1, "outcome": "pass", "result_blake3": "result",
                      "repeated_timing": {"engine_preparation_ns": preparation,
                                          "instantiation_ns": instantiation,
                                          "instances": instances, "invocations": count}}
            row["samples"].append(sample)
        result["rows"].append(row)
    return result


def compare(calibration=None, observed=None, target=20):
    calibration = report() if calibration is None else calibration
    observed = report(20) if observed is None else observed
    return advisor.compare(calibration, calibration, observed, observed, 1, 3, "warm", target)


class CostAdvisorTests(unittest.TestCase):
    def test_retained_instance_model_matches_independent_observed_totals(self):
        result = compare()
        self.assertEqual(result["recommendation"], "cranelift")
        self.assertEqual(result["crossover"]["range_invocations"], {"minimum": "10", "maximum": "10"})
        backend = result["backends"]["cranelift"]
        self.assertEqual(backend["model_samples"][0], {"fixed_ns": "103", "per_invocation_ns": "3"})
        self.assertEqual(backend["model_check"]["observed_total"]["minimum_ns"], "163")
        self.assertTrue(backend["model_check"]["sample_envelopes_overlap"])
        self.assertEqual(backend["model_check"]["observed_minus_model_range_ns"], ["0", "0"])

    def test_repeated_instantiation_scales_each_measured_instance(self):
        result = compare(report(policy="repeated_instantiation"),
                         report(20, policy="repeated_instantiation"))
        model = result["backends"]["cranelift"]["model_samples"][0]
        self.assertEqual(model, {"fixed_ns": "100", "per_invocation_ns": "6"})
        self.assertEqual(result["backends"]["cranelift"]["model_check"]["observed_total"]["minimum_ns"], "220")
        self.assertEqual(result["recommendation"], "cranelift")

    def test_changed_compilation_cost_moves_crossover(self):
        result = compare(report(compilation=(180, 20)), report(20, compilation=(180, 20)), target=40)
        self.assertEqual(result["crossover"]["range_invocations"], {"minimum": "20", "maximum": "20"})
        self.assertEqual(result["recommendation"], "cranelift")

    def test_no_crossover_does_not_force_an_intersection(self):
        result = compare(report(compilation=(10, 20), rates=(2, 2)),
                         report(20, compilation=(10, 20), rates=(2, 2)))
        self.assertEqual(result["crossover"]["status"], "no_positive_crossover")
        self.assertIsNone(result["crossover"]["range_invocations"])
        self.assertEqual(result["recommendation"], "cranelift")
        result = compare(report(compilation=(10, 20)), report(20, compilation=(10, 20)))
        self.assertEqual(result["crossover"]["status"], "no_positive_crossover")

    def test_overlap_and_unsupported_model_have_no_recommendation(self):
        result = compare(target=10)
        self.assertEqual(result["status"], "cost_ranges_overlap")
        self.assertIsNone(result["recommendation"])
        observed = report(20, rates=(100, 100))
        result = compare(observed=observed)
        self.assertEqual(result["status"], "model_not_supported")
        self.assertIsNone(result["recommendation"])
        result = advisor.compare(report(), report(), None, None, 1, 3, "warm", 20)
        self.assertEqual(result["status"], "observed_evidence_absent")
        self.assertIsNone(result["recommendation"])

    def test_sample_envelopes_produce_a_crossover_range(self):
        left = [(Fraction(100), Fraction(2)), (Fraction(120), Fraction(2))]
        right = [(Fraction(20), Fraction(10)), (Fraction(40), Fraction(10))]
        self.assertEqual(advisor.crossover(left, right)["range_invocations"],
                         {"minimum": "15/2", "maximum": "25/2"})

    def test_host_source_configuration_tools_and_units_must_match(self):
        mutations = [
            lambda value: value["host"].update(cpu="other CPU"),
            lambda value: value.update(binary_blake3="other binary"),
            lambda value: value.update(commit="other source"),
            lambda value: value["configuration"].update(codegen={"optimization": "other"}),
            lambda value: value["identities"]["wasmtime"].update(version="2"),
            lambda value: value["identities"]["wasmtime"].update(outcome="unavailable"),
            lambda value: value["rows"][0].update(unit="case"),
            lambda value: value["rows"][0].update(case_blake3="other inputs"),
            lambda value: value["rows"][0]["repeated_workload"].update(source_blake3="other Wasm"),
            lambda value: value["rows"][0]["repeated_workload"].update(instance_policy="repeated_instantiation"),
        ]
        for mutation in mutations:
            changed = report()
            mutation(changed)
            with self.subTest(mutation=mutation), self.assertRaises(advisor.EvidenceError):
                advisor.compare(changed, report(), report(20), report(20), 1, 3, "warm", 20)

    def test_failed_incomplete_and_unavailable_evidence_is_rejected(self):
        for outcome in ("fail", "timeout", "storage_limit", "unavailable", "unverified", "harness_error"):
            changed = report()
            changed["rows"][0]["samples"][0]["outcome"] = outcome
            with self.subTest(outcome=outcome), self.assertRaises(advisor.EvidenceError):
                compare(changed)
        for mutation in (
                lambda value: value["rows"][1]["samples"].pop(),
                lambda value: value["rows"][0]["samples"][1].pop("result_blake3"),
                lambda value: value["rows"][0]["samples"][1]["repeated_timing"].update(invocations=3),
                lambda value: value["rows"][0]["samples"][1].update(total_ns=1),
                lambda value: value["rows"].append(deepcopy(value["rows"][0]))):
            changed = report()
            mutation(changed)
            with self.subTest(mutation=mutation), self.assertRaises(advisor.EvidenceError):
                compare(changed)

    def test_incomplete_input_cycles_cannot_support_cost_conversion(self):
        with self.assertRaises(advisor.EvidenceError):
            compare(report(3))
        with self.assertRaises(advisor.EvidenceError):
            compare(target=3)
        with self.assertRaises(advisor.EvidenceError):
            compare(observed=report())

    def test_cold_engine_cost_remains_in_each_module_lifetime(self):
        calibration = report(cache="cold")
        observed = report(20, cache="cold")
        result = advisor.compare(calibration, calibration, observed, observed, 1, 3, "cold", 20)
        self.assertEqual(result["backends"]["cranelift"]["model_samples"][0]["fixed_ns"], "113")

    def test_cli_retains_report_hashes_and_rejects_incompatible_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            calibration = root / "calibration.json"
            observed = root / "observed.json"
            calibration.write_text(json.dumps(report()), encoding="utf-8")
            observed.write_text(json.dumps(report(20)), encoding="utf-8")
            command = [sys.executable, str(SCRIPT), "compare", "--cranelift-report", str(calibration),
                       "--observed-report", str(observed), "--seed", "1", "--size", "3", "--cache", "warm",
                       "--invocations", "20"]
            process = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertEqual(process.returncode, 0, process.stderr)
            result = json.loads(process.stdout)
            self.assertEqual(result["recommendation"], "cranelift")
            self.assertEqual(len(result["evidence"]["cranelift"]["sha256"]), 64)
            changed = report(20)
            changed["host"]["cpu"] = "other CPU"
            observed.write_text(json.dumps(changed), encoding="utf-8")
            process = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertEqual(process.returncode, 2, process.stderr)
            result = json.loads(process.stdout)
            self.assertEqual(result["status"], "rejected")
            self.assertIsNone(result["recommendation"])


if __name__ == "__main__":
    unittest.main()

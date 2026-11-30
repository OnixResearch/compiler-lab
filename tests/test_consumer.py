"""Check external evidence acceptance boundaries."""

from copy import deepcopy
import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest


SPEC = importlib.util.spec_from_file_location(
    "consume", Path(__file__).resolve().parents[1] / "examples/consume.py"
)
consume = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(consume)


def case_report():
    return {
        "schema": 1, "seed": (1 << 64) - 1,
        "expected": [(1 << 53) + 1, (1 << 64) - 1],
        "observations": [{
            "backend": "clif-interpreter", "phase": "compile_and_execute",
            "outcome": "pass", "values": [(1 << 53) + 1, (1 << 64) - 1],
            "process": {"status": "success", "exit_code": 0}, "rust_run": None,
        }],
    }


def campaign():
    return {
        "schema": 1,
        "config": {"schema": 1, "lane": "clif", "toolchain": "1.99.0", "timeout_ms": 10000},
        "requested_cases": 1, "completed_cases": 1, "passed_cases": 1, "failed_cases": 0,
        "results": [case_report()],
    }


class EvidenceContractTests(unittest.TestCase):
    def test_partial_campaigns_do_not_pass(self):
        report = campaign()
        report["requested_cases"] = 2
        self.assertEqual(consume.campaign(report), "incomplete")
        report["completed_cases"] = 2
        with self.assertRaises(consume.EvidenceError):
            consume.campaign(report)

    def test_unsupported_versions_and_unversioned_configurations_are_rejected(self):
        for family, reader, report in [
            ("case", consume.case_report, case_report()),
            ("campaign", consume.campaign, campaign()),
            ("benchmark", consume.benchmark, {"schema": 1}),
        ]:
            report["schema"] = 2
            with self.subTest(family=family), self.assertRaises(consume.EvidenceError):
                reader(report)
        for version in [None, True, 2]:
            config = campaign()["config"]
            config["schema"] = version
            with self.assertRaises(consume.EvidenceError):
                consume.configuration(config)

    def test_missing_process_or_value_evidence_cannot_pass(self):
        for key in ["process", "values"]:
            report = case_report()
            report["observations"][0].pop(key)
            with self.subTest(key=key), self.assertRaises(consume.EvidenceError):
                consume.case_report(report)

    def test_frontend_success_cannot_replace_runtime_output(self):
        report = case_report()
        frontend = {
            "backend": "bend-typecheck", "phase": "verify", "outcome": "pass",
            "values": None, "process": {"status": "success", "exit_code": 0},
        }
        report["observations"].append(frontend)
        self.assertEqual(consume.case_report(report), "pass")
        report["observations"] = [frontend]
        with self.assertRaises(consume.EvidenceError):
            consume.case_report(report)
        frontend["backend"] = "clif-interpreter"
        with self.assertRaises(consume.EvidenceError):
            consume.case_report(report)

    def test_json_words_remain_exact_above_the_javascript_limit(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            original = case_report()
            path.write_text(json.dumps(original), encoding="utf-8")
            decoded = consume.load(path)
            self.assertEqual(decoded["expected"], [(1 << 53) + 1, (1 << 64) - 1])
            self.assertEqual(consume.case_report(decoded), "pass")
            decoded["observations"][0]["values"][0] = 1 << 53
            with self.assertRaises(consume.EvidenceError):
                consume.case_report(decoded)

    def test_passing_benchmarks_require_complete_raw_samples(self):
        report = {
            "schema": 1, "kind": "compiler-lab-benchmark", "outcome": "pass",
            "configuration": {"samples": 2},
            "rows": [{"unit": "case", "case_blake3": "identity", "outcome": "pass",
                      "samples": [{"warmup": False, "outcome": "pass"}]}],
        }
        with self.assertRaises(consume.EvidenceError):
            consume.benchmark(report)
        report["rows"][0]["samples"].append({"warmup": False, "outcome": "pass"})
        self.assertEqual(consume.benchmark(report), "pass")
        report["rows"][0]["samples"][1]["outcome"] = "unavailable"
        with self.assertRaises(consume.EvidenceError):
            consume.benchmark(report)

    def test_absent_companion_sources_prevent_bundle_acceptance(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "case.json").write_text(json.dumps({
                "schema": 1, "seed": 1, "inputs": [[0, (1 << 64) - 1]], "steps": [],
            }), encoding="utf-8")
            (root / "config.json").write_text(json.dumps(campaign()["config"]), encoding="utf-8")
            with self.assertRaises(consume.EvidenceError):
                consume.bundle(root)

    def test_unknown_families_cannot_convert_a_zero_exit_into_a_proof(self):
        with self.assertRaises(consume.EvidenceError):
            consume.inspect("proof", "report.json")

    def test_non_success_outcomes_remain_distinct_from_pass(self):
        for outcome in ["unavailable", "oracle_disagreement", "unverified", "timeout", "unknown_future_outcome"]:
            report = deepcopy(campaign())
            report["results"][0]["observations"][0]["outcome"] = outcome
            report["results"][0]["observations"][0]["values"] = None
            report["passed_cases"] = 0
            report["failed_cases"] = 1
            self.assertEqual(consume.campaign(report), "non_success")

    def test_failure_and_unverified_counts_need_different_evidence(self):
        report = campaign()
        result = report["results"][0]
        obs = result["observations"]
        missing = {**obs[0], "backend": "missing", "outcome": "unavailable", "values": None}
        obs.append(missing)
        report.update(passed_cases=0, failed_cases=0, unverified_cases=1)
        self.assertEqual(consume.campaign(report), "non_success")
        obs.append({**missing, "backend": "broken", "outcome": "compiler_failure"})
        with self.assertRaises(consume.EvidenceError):
            consume.campaign(report)
        report.update(failed_cases=1, unverified_cases=0)
        self.assertEqual(consume.campaign(report), "non_success")
        obs.reverse()
        self.assertEqual(consume.campaign(report), "non_success")

    def test_feedback_agreement_is_not_scored_agreement(self):
        passed = {"outcome": "pass", "agreement": True,
                  "results": [{"outcome": "pass", "agreement": True}]}
        report = {
            "schema": 1, "kind": "native_candidate_comparison",
            "comparison_identity": "a" * 64, "feedback_identity": "b" * 64,
            "scored_identity": "c" * 64, "attempt_budget": 2, "attempts": 1,
            "feedback_budget": 1, "feedback_calls": 1, "feedback_set": passed,
            "first_attempt": {"outcome": "not_scored"}, "scored_set": {"outcome": "not_scored"},
            "outcome": "pass",
        }
        self.assertEqual(consume.native_comparison(report), "feedback_only")
        report["scored_set"] = {"outcome": "failure", "agreement": False}
        report["first_attempt"] = {"outcome": "failure", "agreement": False}
        report["outcome"] = "failure"
        self.assertEqual(consume.native_comparison(report), "non_success")
        report["outcome"] = "pass"
        with self.assertRaises(consume.EvidenceError):
            consume.native_comparison(report)
        report["outcome"] = "failure"
        report["feedback_calls"] = 2
        with self.assertRaises(consume.EvidenceError):
            consume.native_comparison(report)
        report["feedback_calls"] = 1
        report["feedback_set"] = {"outcome": "failure", "agreement": False}
        report["first_attempt"] = passed
        report["scored_set"] = passed
        report["outcome"] = "pass"
        self.assertEqual(consume.native_comparison(report), "pass")


ROOT = Path(__file__).resolve().parents[1]
ARTIFACT_REPORT = ROOT / "src/validation/repair/submissions/artifact/report.json"
REPAIR_REPORT = ROOT / "tests/fixtures/consumer/repair-submit.json"
REPAIR_RUN = ROOT / "tests/fixtures/consumer/repair-run.json"
REPAIR_SEMANTICS = ROOT / "tests/fixtures/consumer/repair-semantics.json"


class ProofConsumerTests(unittest.TestCase):
    def test_verus_artifact_receipt_passes_and_incomplete_controls_fail(self):
        self.assertEqual(consume.inspect("verus-artifact", ARTIFACT_REPORT), "pass")
        report = deepcopy(consume.load(ARTIFACT_REPORT))
        report["outcome"] = "unavailable"
        self.assertEqual(consume.verus_artifact(report), "non_success")
        report = deepcopy(consume.load(ARTIFACT_REPORT))
        report["evidence"]["controls"] = []
        with self.assertRaises(consume.EvidenceError):
            consume.verus_artifact(report)
        report = deepcopy(consume.load(ARTIFACT_REPORT))
        report["claim"] = "other"
        with self.assertRaises(consume.EvidenceError):
            consume.verus_artifact(report)

    def test_repair_submission_requires_every_acceptance_gate(self):
        self.assertEqual(consume.inspect("repair", REPAIR_REPORT), "pass")
        report = deepcopy(consume.load(REPAIR_REPORT))
        report["outcome"] = "fail"
        self.assertEqual(consume.repair(report), "non_success")
        report = deepcopy(consume.load(REPAIR_REPORT))
        report["check"]["accepted"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_REPORT))
        report["edit_mode"] = "implementation"
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_REPORT))
        report["artifact"]["recheck"] = {
            "verus_reexecuted": True,
            "rustc_reexecuted": False,
        }
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)


    def test_repair_run_requires_every_candidate(self):
        self.assertEqual(consume.inspect("repair", REPAIR_RUN), "pass")
        report = deepcopy(consume.load(REPAIR_RUN))
        report["outcome"] = "fail"
        self.assertEqual(consume.repair(report), "non_success")
        report = deepcopy(consume.load(REPAIR_RUN))
        report["candidates"][0]["accepted"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["candidates"][0]["acceptance_trace"]["accepted"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["candidates"][0]["claim"]["checked_source_blake3"] = "short"
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["candidates"][0]["claim"]["contract"]["contract_blake3"] = "short"
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["summary"]["checked"] = 2
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["summary"]["unknown"] = 1
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)
        report = deepcopy(consume.load(REPAIR_RUN))
        report["refinement"]["passed"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair(report)


    def test_repair_semantics_requires_every_spec_control(self):
        self.assertEqual(consume.inspect("repair-semantics", REPAIR_SEMANTICS), "pass")
        report = deepcopy(consume.load(REPAIR_SEMANTICS))
        report["outcome"] = "fail"
        self.assertEqual(consume.repair_semantics(report), "non_success")
        report = deepcopy(consume.load(REPAIR_SEMANTICS))
        report["cases"][1]["passed"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair_semantics(report)
        report = deepcopy(consume.load(REPAIR_SEMANTICS))
        report["cases"][0]["verdict"]["corrected"] = False
        with self.assertRaises(consume.EvidenceError):
            consume.repair_semantics(report)
        report = deepcopy(consume.load(REPAIR_SEMANTICS))
        report["domain_inputs"] = 0
        with self.assertRaises(consume.EvidenceError):
            consume.repair_semantics(report)
        report = deepcopy(consume.load(REPAIR_SEMANTICS))
        report["safety"] = "other"
        with self.assertRaises(consume.EvidenceError):
            consume.repair_semantics(report)


    def test_native_accept_writes_a_bound_receipt(self):
        report = {
            "schema": 1,
            "claim": "universal-lab-eval-result-termination-abi-event-memory-v2",
            "proof_domain": "Every input under the retained valid-call preconditions.",
            "outcome": "pass",
            "passed": True,
            "results": [{
                "outcome": "pass",
                "identity": "1" * 64,
                "kernel_runs": 2,
                "machine_proof": "retained",
                "controls": [{"rejected": True}],
            }],
        }
        with tempfile.TemporaryDirectory() as directory:
            report_path = Path(directory) / "report.json"
            report_path.write_text(json.dumps(report))
            out = Path(directory) / "consumer.json"
            self.assertEqual(consume.accept_native(report_path, "cmd", out), "pass")
            receipt = json.loads(out.read_text())
            self.assertEqual(receipt["mode"], "report-only")
            self.assertEqual(
                receipt["report_sha256"],
                hashlib.sha256(report_path.read_bytes()).hexdigest(),
            )
            report["outcome"] = "fail"
            report_path.write_text(json.dumps(report))
            with self.assertRaises(consume.EvidenceError):
                consume.accept_native(report_path, "cmd", out)

    def test_tracked_native_recheck_matches_its_consumer_receipt(self):
        root = Path(__file__).resolve().parents[1] / "validation/assembly-evidence"
        report_path = root / "native-recheck-report.json"
        self.assertEqual(
            consume.native_artifact(consume.load(report_path)),
            "inspection",
        )
        receipt = consume.load(root / "native-consumer.json")
        self.assertEqual(receipt["outcome"], "pass")
        self.assertEqual(receipt["mode"], "report-only")
        self.assertEqual(
            receipt["report_sha256"],
            hashlib.sha256(report_path.read_bytes()).hexdigest(),
        )

    def test_native_artifact_requires_runs_and_controls(self):
        report = {
            "schema": 1,
            "claim": "universal-lab-eval-result-termination-abi-event-memory-v2",
            "proof_domain": "Every input under the retained valid-call preconditions.",
            "outcome": "pass",
            "passed": True,
            "results": [{
                "outcome": "pass",
                "identity": "1" * 64,
                "kernel_runs": 2,
                "machine_proof": "retained",
                "controls": [{"rejected": True}],
            }],
        }
        self.assertEqual(consume.native_artifact(report), "inspection")
        report["outcome"] = "fail"
        self.assertEqual(consume.native_artifact(report), "non_success")
        for change in ["identity", "kernel_runs", "controls"]:
            report = {
                "schema": 1,
                "claim": "universal-lab-eval-result-termination-abi-event-memory-v2",
                "proof_domain": "Every input under the retained valid-call preconditions.",
                "outcome": "pass",
                "passed": True,
                "results": [{
                    "outcome": "pass",
                    "identity": "1" * 64,
                    "kernel_runs": 2,
                    "machine_proof": "retained",
                    "controls": [{"rejected": True}],
                }],
            }
            if change == "identity":
                report["results"][0]["identity"] = "short"
            elif change == "kernel_runs":
                report["results"][0]["kernel_runs"] = 1
            else:
                report["results"][0]["controls"] = [{"rejected": False}]
            with self.subTest(change=change), self.assertRaises(consume.EvidenceError):
                consume.native_artifact(report)


if __name__ == "__main__":
    unittest.main()

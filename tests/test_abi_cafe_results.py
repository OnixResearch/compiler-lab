"""ABI Cafe result checks without a host-specific compiler run."""

import copy
import json
from pathlib import Path
import unittest

from validation.abi_cafe.results import check_report

LANE = Path(__file__).resolve().parents[1] / "validation/abi_cafe"


class AbiCafeResultsTest(unittest.TestCase):
    def setUp(self):
        receipt = json.loads((LANE / "receipt.json").read_text())
        self.manifest = json.loads((LANE / "profile.json").read_text())
        self.report = {"summary": receipt["summary"], "tests": [
            {"key": t["key"], "results": {"ran_to": t["ran_to"], "check": t["check"]}}
            for t in receipt["tests"]
        ]}
        self.check = self.report["tests"][0]["results"]["check"]

    def test_a_pass_summary_cannot_supply_missing_results(self):
        for test in self.report["tests"]:
            del test["results"]["check"]["subtest_checks"]
        self.assertEqual(check_report(self.report, self.manifest)["status"], "incomplete")

    def test_a_success_row_with_the_other_direction_does_not_count(self):
        self.check["subtest_names"][1] = self.report["tests"][1]["results"]["check"]["subtest_names"][1]
        verdict = check_report(self.report, self.manifest)
        self.assertEqual((verdict["status"], verdict["position"]), ("incomplete", 2))

    def test_an_extra_row_cannot_replace_a_declared_result(self):
        self.check["subtest_names"].append(self.check["subtest_names"][0] + "_other")
        self.check["subtest_checks"].append({"result": {"Ok": None}})
        self.assertEqual(check_report(self.report, self.manifest)["status"], "incomplete")

    def test_bind_an_error_to_its_reported_position_not_manifest_order(self):
        self.check["subtest_names"].reverse()
        self.check["subtest_checks"].reverse()
        name = self.check["subtest_names"][1].rsplit("::", 1)[1]
        self.check["subtest_checks"][1]["result"] = {"Err": "wrong return value"}
        verdict = check_report(self.report, self.manifest)
        self.assertEqual((verdict["status"], verdict["function"]), ("value-error", name))
        self.assertEqual(verdict["derived_summary"]["num_failed"], 1)
        self.assertIn("summary.num_failed", verdict["conflicts"])

    def test_a_malformed_result_is_not_a_value_error(self):
        for result in (None, {}, {"Ok": False}, {"Ok": None, "Err": "bad"}):
            with self.subTest(result=result):
                self.check["subtest_checks"][0]["result"] = result
                self.assertEqual(check_report(self.report, self.manifest)["status"], "incomplete")

    def test_pair_and_report_flags_must_match_the_results(self):
        for field in ("pair", "summary"):
            report = copy.deepcopy(self.report)
            if field == "pair":
                report["tests"][0]["results"]["check"]["all_passed"] = False
            else:
                report["summary"]["num_skipped"] = False  # Not an integer count of zero.
            self.assertEqual(check_report(report, self.manifest)["status"], "inconsistent-summary")

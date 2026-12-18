import copy
import unittest

from validation.operation_masks.report import CATALOGUE, U64_MAX, mask_record, report


def attempt(index, start, end, outcome, entries=(), failures=()):
    return {
        "index": index, "seed": (U64_MAX + index) & U64_MAX,
        "start_ns": start, "end_ns": end, "outcome": outcome,
        "region_entries": [["cranelift-codegen/src/lib.rs", line, 1] for line in entries],
        "replayed_failure_signatures": list(failures),
    }


def fixture():
    controls = {
        "instrumented_binary_blake3": "a" * 64, "machine": "machine-1",
        "backend_options": {"opt_level": "speed"}, "cache_policy": "warm",
        "resource_limits": {"worker_timeout_ns": 40}, "generator": "scalar-v2",
        "case_size": 24, "metric": "compiler-region",
    }
    subset = mask_record(["add", "and", "shl", "signed_max", "sub"], 42)
    pairs = [
        {"pair_id": name, "campaign_seed": U64_MAX, "subset_mask": subset}
        for name in ("tie", "negative", "changed", "missing")
    ]
    plan = {"schema": 1, "budget_ns": 100, "controls": controls, "pairs": pairs}
    full = mask_record(CATALOGUE)

    def arm(pair_id, kind, attempts, budget=100):
        return {
            "pair_id": pair_id, "arm": kind, "mask": full if kind == "full" else subset,
            "campaign_seed": U64_MAX, "controls": copy.deepcopy(controls),
            "budget_ns": budget, "setup_ns": 30, "elapsed_ns": budget + 5,
            "stop_reason": "deadline", "attempts": attempts,
        }

    arms = [
        arm("tie", "full", [attempt(0, 30, 70, "timeout"), attempt(1, 70, 100, "pass", [9])]),
        arm("tie", "subset", [attempt(0, 30, 105, "incomplete")]),
        arm("negative", "subset", [attempt(0, 30, 60, "pass", [1])]),
        arm("negative", "full", [
            attempt(0, 30, 60, "failure", [1, 2], ["failure-A"]),
            attempt(1, 60, 90, "failure", [2, 3], ["failure-A", "failure-B"]),
            attempt(2, 90, 105, "failure", [7], ["late-failure"]),
        ]),
        arm("changed", "full", []),
        arm("changed", "subset", [attempt(0, 30, 150, "pass", [4])], budget=200),
        arm("missing", "subset", []),
        arm("undeclared", "full", []),
    ]
    return plan, {"schema": 1, "arms": arms}


class PairedCostReportTests(unittest.TestCase):
    def test_equal_cost_keeps_ties_timeouts_and_negative_differences(self):
        plan, arms = fixture()
        result = report(plan, arms)
        self.assertEqual(result["planned_pairs"], 4)
        self.assertEqual(result["recorded_arms"], 8)
        self.assertEqual(result["eligible_pairs"], 2)
        self.assertEqual(result["ineligible_pairs"], 2)
        tie, negative, changed, missing = result["pairs"]
        self.assertEqual(tie["subset_minus_full"], {
            "distinct_regions": 0, "executed_trials": 0, "elapsed_ns": 0,
            "timeouts": -1, "distinct_replayed_failures": 0,
        })
        self.assertEqual(tie["arms"][0]["evidence"], arms["arms"][0])
        self.assertEqual(tie["arms"][0]["metrics"]["attempted_trials"], 2)
        self.assertEqual(negative["subset_minus_full"], {
            "distinct_regions": -2, "executed_trials": -1, "elapsed_ns": 0,
            "timeouts": 0, "distinct_replayed_failures": -2,
        })
        self.assertEqual(negative["arms"][1]["metrics"]["replayed_failure_signatures"],
                         ["failure-A", "failure-B"])
        self.assertFalse(changed["eligible"])
        self.assertIsNone(changed["subset_minus_full"])
        self.assertEqual(changed["arms"][1]["metrics"]["elapsed_ns"], 205)
        self.assertEqual(changed["arms"][1]["metrics"]["distinct_regions"], 1)
        self.assertFalse(missing["eligible"])
        self.assertIsNone(missing["subset_minus_full"])
        self.assertEqual(result["unexpected_arms"], [arms["arms"][-1]])

    def test_control_seed_order_and_deadline_mismatch_refuse_pairs(self):
        for key, value in [
            ("cache_policy", "cold"), ("machine", "different-machine"),
            ("instrumented_binary_blake3", "b" * 64),
        ]:
            with self.subTest(control=key):
                plan, arms = fixture()
                arms["arms"][0]["controls"][key] = value
                tie = report(plan, arms)["pairs"][0]
                self.assertFalse(tie["eligible"])
                self.assertIn("full: controls differs from the declaration", tie["ineligible_reasons"])
        plan, arms = fixture()
        arms["arms"][0]["attempts"][1]["seed"] = 1
        arms["arms"][1]["stop_reason"] = "trial limit"
        arms["arms"][:2] = arms["arms"][:2][::-1]
        reasons = report(plan, arms)["pairs"][0]["ineligible_reasons"]
        self.assertEqual(len(reasons), 3)
        self.assertTrue(any("arm order" in reason for reason in reasons))
        self.assertTrue(any("seed sequence" in reason for reason in reasons))
        self.assertTrue(any("reach its deadline" in reason for reason in reasons))

    def test_reject_plan_with_unknown_metric_or_invalid_subset(self):
        plan, arms = fixture()
        plan["controls"]["metric"] = "operation-histogram"
        with self.assertRaises(ValueError):
            report(plan, arms)
        plan, arms = fixture()
        plan["pairs"][0]["subset_mask"] = mask_record(CATALOGUE, 42)
        with self.assertRaises(ValueError):
            report(plan, arms)
        plan, arms = fixture()
        plan["pairs"][0]["subset_mask"] = mask_record(["zzz"], 42)
        with self.assertRaises(ValueError):
            report(plan, arms)


if __name__ == "__main__":
    unittest.main()

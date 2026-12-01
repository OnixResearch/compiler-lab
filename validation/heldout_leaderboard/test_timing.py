import copy
import unittest

from timing import SCHEMA, policy_digest, summarize, validate_policy


def fixture(cases=(("a", 0, 200),)):
    policy = {
        "supervisor_sha256": "a" * 64,
        "host_sha256": "b" * 64,
        "pinned_cpu": 2,
        "clock": "monotonic",
        "clock_scope": "supervisor batch",
        "reset_policy": "reset before batch",
        "load_policy": "dedicated host",
        "frequency_policy": "fixed",
        "batch_repetitions": 3,
        "timeout_ns": 10_000,
        "warmup_pairs": 5,
        "timed_pairs": 30,
        "bootstrap_seed": 17,
        "bootstrap_resamples": 200,
    }
    schedule, rows = [], []
    count, tick = 0, 0
    for name, replicate, baseline_ns in cases:
        identity = {
            "case": name,
            "replicate": replicate,
            "case_sha256": name * 64,
            "candidate_sha256": "d" * 64,
            "baseline_sha256": "e" * 64,
            "batch_inputs": 2,
        }
        schedule.append(identity)
        pairs = []
        for index in range(35):
            roles = ["baseline", "candidate"]
            if index % 2:
                roles.reverse()
            pair = []
            for role in roles:
                duration = 100 if index < 5 or role == "candidate" else baseline_ns
                if isinstance(duration, tuple):
                    duration = duration[index - 5]
                count += 6
                pair.append({
                    "role": role,
                    "dispatch_count": count,
                    "completion_count": count,
                    "validated_count": count,
                    "start_ns": tick,
                    "end_ns": tick + duration,
                    "overhead_ns": 4,
                    "correct": True,
                    "abi_ok": True,
                })
                tick += duration + 1
            pairs.append(pair)
        rows.append({**identity, "pairs": pairs})
    evidence = {"schema": SCHEMA, "policy_sha256": policy_digest(policy),
                "host_sha256": policy["host_sha256"], "rows": rows}
    return policy, evidence, schedule


class TimingTests(unittest.TestCase):
    def test_complete_pairs(self):
        policy, evidence, schedule = fixture()
        result = summarize(policy, evidence, schedule)
        self.assertEqual(result["geomean_speedup"], 2)
        self.assertEqual(result["ci95"], [2, 2])
        self.assertEqual(result["advantage"], "candidate")
        replicate = result["cases"][0]["replicates"][0]
        self.assertEqual(replicate["speedup"], {"q1": 2, "median": 2, "q3": 2})
        self.assertEqual(len(replicate["pairs"]), 30)
        self.assertEqual(replicate["pairs"][0], {
            "order": ["candidate", "baseline"], "baseline_ns": 200, "candidate_ns": 100,
            "overhead_ns": {"baseline": 4, "candidate": 4}, "speedup": 2,
        })

    def test_bootstrap_resamples_pairs_within_a_case(self):
        args = fixture((("a", 0, (50,) * 15 + (200,) * 15),))
        result = summarize(*args)
        self.assertEqual(result["geomean_speedup"], 1.25)
        self.assertEqual(result["ci95"], [0.5, 2])
        self.assertEqual(result["cases"][0]["speedup"], {"q1": 0.5, "median": 1.25, "q3": 2})

    def test_interval_across_one_with_unequal_replicate_counts(self):
        args = fixture((("a", 0, 50), ("b", 0, 200), ("b", 1, 200)))
        result = summarize(*args)
        self.assertEqual(result["geomean_speedup"], 1)
        self.assertEqual(result["ci95"], [0.5, 2])
        self.assertEqual(result["advantage"], "unresolved")
        self.assertEqual(result, summarize(*args))

    def test_forged_completion(self):
        policy, evidence, schedule = fixture()
        pair = evidence["rows"][0]["pairs"][-1]
        pair[1]["completion_count"] = pair[0]["completion_count"]
        with self.assertRaisesRegex(ValueError, "owner completion"):
            summarize(policy, evidence, schedule)

    def test_incomplete_pairs(self):
        policy, evidence, schedule = fixture()
        for omit_sample in (False, True):
            with self.subTest(omit_sample=omit_sample):
                incomplete = copy.deepcopy(evidence)
                pairs = incomplete["rows"][0]["pairs"]
                (pairs[-1] if omit_sample else pairs).pop()
                with self.assertRaisesRegex(ValueError, "incomplete owner timing pair"):
                    summarize(policy, incomplete, schedule)

    def test_changed_host_and_policy(self):
        policy, evidence, schedule = fixture()
        with self.assertRaisesRegex(ValueError, "host mismatch"):
            summarize(policy, {**evidence, "host_sha256": "c" * 64}, schedule)
        with self.assertRaisesRegex(ValueError, "policy mismatch"):
            summarize({**policy, "load_policy": "different"}, evidence, schedule)

    def test_invalid_clock_order_identity_and_abi(self):
        policy, evidence, schedule = fixture()
        for key, value, error in (
            ("start_ns", 0, "clock"),
            ("role", "candidate", "pair order"),
            ("abi_ok", 1, "owner completion"),
            ("elapsed_ns", 200, "incomplete owner timing pair"),
        ):
            with self.subTest(key=key):
                changed = copy.deepcopy(evidence)
                changed["rows"][0]["pairs"][6][0][key] = value
                with self.assertRaisesRegex(ValueError, error):
                    summarize(policy, changed, schedule)
        with self.assertRaisesRegex(ValueError, "row identity"):
            summarize(policy, evidence, [{**schedule[0], "case_sha256": "c" * 64}])

    def test_invalid_policy_values(self):
        policy, _, _ = fixture()
        validate_policy(policy)
        for key, value in (("cold", True), ("warmup_pairs", 5.0), ("timed_pairs", 29),
                           ("batch_repetitions", True), ("supervisor_sha256", "A" * 64),
                           ("bootstrap_resamples", 0), ("clock_scope", "")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate_policy({**policy, key: value})


if __name__ == "__main__":
    unittest.main()

"""Synthetic controls. No provider, native calls, or private records."""
import copy
from pathlib import Path
import tempfile
import unittest

from baseline import source
from native import verify
from protocol import (PARTITION_FIELDS, Objects, compact, selection, sha, structural,
                      validate_lock)
from run import check_snapshot, index_identity, owner_samples, score


def hash_text(text):
    return sha(text.encode())


class BoardTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.objects = Objects(self.root)
        self.public = {"schema": 1, "seed": 12, "inputs": [[0, 0]],
                       "steps": [{"kind": "scalar", "op": "add", "immediate": 0}]}
        self.private = [{**self.public, "inputs": [[n, 519] for n in range(1, 129)]},
                        {**self.public, "inputs": [[n, 911] for n in range(1, 129)]}]
        public = [self.public, self.public]
        self.policy = dict(zip(PARTITION_FIELDS, (1, hash_text("semantic"), sha(compact(public)),
                           sha(compact(self.private)), 2, 1, "one per call", "freeze first")))
        self.first, self.final = [b"wrong result", b"correct result"]
        public_pin, private_pin = self.put(public), self.put(self.private)
        self.id0, self.id1 = self.put(self.first), self.put(self.final)
        self.base = self.put(b"clang output")
        group = {"case": "add", "partition": self.put(self.policy), "feedback": public_pin,
                 "private": private_pin, "structural_sha256": structural(self.public),
                 "teacher_bytes_sha256": hash_text("seen"), "baseline_c_sha256": self.put(source(self.public)),
                 "baseline_assembly_sha256": self.base}
        self.lock = {"schema": 1, "kind": "heldout-leaderboard-lock", "groups": [group],
                     "split": {"rule": "structural family", "teacher_configurations": [self.put({"name": "teacher"})],
                               "training": [{"semantic_sha256": hash_text("train"),
                                             "structural_sha256": hash_text("other"),
                                             "bytes_sha256": hash_text("seen")}]},
                     "entrants": {"repair": {"model": "declared", "revision": "r1", "prompt_sha256": self.put(b"task"),
                                             "decoding": {}, "generation_limits": {"tokens": 128}, "seeds": [3]}},
                     "host": {"target": "aarch64-apple-darwin", "abi": "apple_aarch64", "isolation": "darwin",
                              "os": "macos", "arch": "aarch64", "cpu": "synthetic", "features": [],
                              "physical_host_sha256": hash_text("host")},
                     "tools": {name: hash_text(name) for name in ("compiler_lab", "isolation", "assembler", "objdump", "clang")},
                     "budgets": {"attempt_budget": 2, "feedback_budget": 1, "timeout_ms": 100, "wall_seconds": 5,
                                 "max_storage_mib": 128, "min_free_mib": 1, "max_steps": 64},
                     "baseline": {"name": "clang-O2", "flags": [], "wrapper_policy": "native-candidate-v1"},
                     "proof": {"policy": "none", "checker_sha256": None, "controls": []}, "timing": None}
        ledger = {"comparison_identity": sha(compact(self.policy)), "finalized": True, "feedback_calls": 1,
                  "submissions": [{"assembly_sha256": identity, "metadata_sha256": None}
                                  for identity in (self.id0, self.id1)]}
        self.lock_sha = sha(compact(self.lock))
        self.seal = {"schema": 1, "kind": "heldout-leaderboard-seal", "lock_sha256": self.lock_sha,
                     "ledgers": {"repair": {"add": ledger}}}
        self.seal_sha = sha(compact(self.seal))
        self.snapshot = {"schema": 1, "policy": self.policy, "feedback_only": False,
                         "feedback": public, "scored": self.private,
                         "ledger": {**ledger, "submissions": [{"assembly": list(code), "assembly_sha256": sha(code),
                                                               "metadata": None} for code in (self.first, self.final)]}}
        self.index = {"schema": 1, "kind": "heldout-leaderboard-receipts", "lock_sha256": self.lock_sha,
                      "seal_sha256": self.seal_sha, "baseline": {"add": [self.base, self.base]},
                      "entrants": {"repair": {"add": {"comparison": self.put(self.snapshot),
                                                      "first": [self.id0, self.id0], "final": [self.id1, self.id1]}}}}

    def put(self, value):
        data = value if isinstance(value, bytes) else compact(value)
        pin = sha(data)
        (self.root / pin).write_bytes(data)
        return pin

    def replay_control(self):
        # Synthetic projection of verdicts from the native adapter contract.
        board = self

        class Projection:
            @staticmethod
            def check_baseline(group, cases):
                if group["baseline_assembly_sha256"] != board.base:
                    raise ValueError("baseline differs")

            @staticmethod
            def __call__(pin, case, semantic, selected):
                if pin != selected["assembly_sha256"]:
                    raise ValueError("source differs")
                if pin == board.id0:
                    return {"outcome": "mismatch"}
                return {"outcome": "pass", "image": {"bytes": 4 if pin == board.id1 else 8, "sha256": pin},
                        "expected": [sum(pair) for pair in case["inputs"]]}

        lock, index, seal = self.lock, self.index, self.seal
        cases, overlap = validate_lock(lock, self.objects)
        selected = selection(seal, lock, self.lock_sha, cases, self.objects)
        index_identity(index, self.lock_sha, self.seal_sha)
        ids = {"lock_sha256": self.lock_sha, "seal_sha256": self.seal_sha,
               "receipts_sha256": sha(compact(index))}
        return score(lock, cases, overlap, seal, selected, index, self.objects, Projection(), ids, None,
                     "qualified_owner_evidence_unavailable")

    def test_repair_has_first_failure_and_final_size_without_time(self):
        report = self.replay_control()
        self.assertEqual(report["byte_overlap"], {"seen": 1, "unseen": 0, "unknown": 0})
        repair = report["entrants"]["repair"]
        self.assertEqual(repair["attempts_by_case"]["add"], {"attempts": 2, "feedback_calls": 1})
        self.assertEqual((repair["first"]["passes"], repair["final"]["passes"]), (0, 2))
        self.assertEqual(report["size_ranks"]["first"], [])
        self.assertEqual(report["size_ranks"]["final"], [{"entrant": "repair", "bytes": 8,
                                                          "baseline_bytes": 16, "rank": 1}])
        self.assertEqual(report["timing_ranks"], {"first": [], "final": []})
        self.assertEqual(report, self.replay_control())

    def test_incomplete_and_wrong_source_do_not_reduce_denominator(self):
        for receipts, outcomes in (([self.id1], ["pass", "receipt_missing"]),
                                   ([self.id0, self.id1], ["receipt_invalid", "pass"])):
            self.index["entrants"]["repair"]["add"]["final"] = receipts
            report = self.replay_control()
            final = report["entrants"]["repair"]["final"]
            self.assertEqual((final["passes"], final["scheduled"]), (1, 2))
            self.assertEqual([row["outcome"] for row in final["rows"]], outcomes)
            self.assertEqual(report["size_ranks"]["final"], [])

    def test_missing_submission_keeps_scheduled_rows(self):
        ledger = self.seal["ledgers"]["repair"]["add"]
        ledger.update(submissions=[], feedback_calls=0)
        self.seal_sha = sha(compact(self.seal))
        self.index["seal_sha256"] = self.seal_sha
        report = self.replay_control()
        for position in ("first", "final"):
            result = report["entrants"]["repair"][position]
            self.assertEqual((result["passes"], result["scheduled"]), (0, 2))
            self.assertEqual([row["outcome"] for row in result["rows"]], ["submission_missing"] * 2)

    def test_absent_baseline_has_no_size_rank(self):
        self.index["baseline"]["add"] = [self.base]
        report = self.replay_control()
        self.assertEqual(report["entrants"]["repair"]["final"]["passes"], 2)
        self.assertEqual(report["size_ranks"]["final"], [])

    def test_feedback_only_and_partition_drift(self):
        cases, _ = validate_lock(self.lock, self.objects)
        ledger = self.seal["ledgers"]["repair"]["add"]
        for patch in ({"feedback_only": True}, {"scored": list(reversed(self.private))}):
            with self.assertRaises(ValueError):
                check_snapshot({**self.snapshot, **patch}, cases["add"], ledger, self.objects)
        invalid = copy.deepcopy(self.lock)
        invalid["budgets"]["attempt_budget"] = 3
        with self.assertRaises(ValueError):
            validate_lock(invalid, self.objects)

    def test_only_independent_owner_pin_authenticates_timing(self):
        supervisor = hash_text("owner")
        ids = {"lock_sha256": self.lock_sha, "seal_sha256": self.seal_sha, "receipts_sha256": hash_text("receipts")}
        self.lock["timing"] = {"supervisor_sha256": supervisor}
        owner = {"schema": 1, "kind": "heldout-leaderboard-owner-timing", **ids,
                 "supervisor_sha256": supervisor, "samples": {}}
        pin = self.put(owner)
        path = self.root / pin
        self.assertEqual(owner_samples(path, pin, None, self.lock, ids)[0], None)
        self.assertEqual(owner_samples(path, hash_text("forgery"), supervisor, self.lock, ids)[0], None)
        self.assertEqual(owner_samples(path, pin, supervisor, self.lock, {**ids, "seal_sha256": self.lock_sha})[0], None)
        self.assertEqual(owner_samples(path, pin, supervisor, self.lock, ids), ({}, None))

    def test_native_pass_requires_all_buffer_and_abi_observations(self):
        case = {**self.public, "buffers": {"input": [23], "output_len": 1}}
        semantic = self.policy["semantic_identity"]
        selected = {"assembly_sha256": self.id1, "metadata_sha256": None}
        budget, tools = (self.lock[key] for key in ("budgets", "tools"))
        image = b"\xc0\x03\x5f\xd6"
        profile = "bounded-buffers-u64-aarch64-v1"
        verdict = {"input": [0, 0], "expected": 0, "actual": 0, "expected_output": [23],
                   "actual_output": [23], "abi_status": 0, "equal": True}
        report = {"schema": 1, "kind": "native_candidate", "reference": "valid", "profile": profile,
                  "semantic_identity": semantic, "assembly_sha256": self.id1, "generation_metadata_trusted": False,
                  "host_os": "macos", "host_arch": "aarch64", "outcome": "pass", "passed": True, "agreement": True,
                  "tools": {"executable_sha256": tools["assembler"], "compiler_lab_executable_sha256": tools["compiler_lab"],
                            "inspection": {"sha256": tools["objdump"]}}, "execution": {"status": "success", "exit_code": 0},
                  "output_stride": 2, "observations": [0, 23], "comparisons": [verdict], "bytes_sha256": sha(image),
                  "artifact_size": len(image), "proof": {"outcome": "unproved"}, "accepted_artifacts": 0}
        files = {"case.json": case, "candidate.s": self.final, "final.bin": image, "report.json": report,
                 "retained.json": {"schema": 1, "case_sha256": sha(compact(case)), "assembly_sha256": self.id1,
                                   "semantic_identity": semantic, "profile": profile, "bytes_sha256": sha(image)},
                 "candidate-options.json": {"common": budget, "isolation": "darwin", "max_steps": budget["max_steps"],
                                            "proofs_root": None, "supplement": None,
                                            "benchmark_samples": 0, "benchmark_warmups": 0},
                 "acceptance-profile.json": {"require_abi": True, "require_exact_outputs": True, "require_proof": False,
                                             "security_boundary": "darwin", "max_steps": budget["max_steps"]},
                 "storage.json": {"error": None}, "isolation-execution.json": {"process_limits_are_not_isolation": True,
                     "boundary": "Darwin Seatbelt security policy", "network": "deny", "writes": "deny", "fork": False},
                 "checker.json": {"expected": [0, 23], "inputs": case["inputs"], "buffers": case["buffers"]},
                 "object-inspection.json": {"admitted": True, "entry_at_start": True, "entry": "_candidate",
                     "extra_data": False, "relocation_count": 0,
                     "sections": [{"size": len(image), "address": 0, "kind": "Text", "relocations": []}],
                     "symbols": [{"name": "_candidate", "address": 0, "undefined": False,
                                  "section": "Section(SectionIndex(1))"}]},
                 "native-artifact.json": {"target": "aarch64-apple-darwin", "call_convention": "apple_aarch64",
                                          "code_address": 0x70_0000_0000, "bytes": list(image)}}

        def get(name):
            value = files[name]
            return value if isinstance(value, bytes) else compact(value)

        self.assertEqual(verify(get, self.lock, case, semantic, selected)["outcome"], "pass")
        for replacement in ({"abi_status": 1}, {"actual_output": []}):
            report["comparisons"] = [{**verdict, **replacement}]
            with self.assertRaises(ValueError):
                verify(get, self.lock, case, semantic, selected)
        report["comparisons"] = [verdict]
        self.lock["proof"]["policy"] = "exact-artifact"
        with self.assertRaises(ValueError):
            verify(get, self.lock, case, semantic, selected)


    def test_truncated_native_report_cannot_admit(self):
        selected = self.seal["ledgers"]["repair"]["add"]["submissions"][1]
        with self.assertRaises(KeyError):
            verify({"report.json": b'{"outcome":"pass"}' }.__getitem__, self.lock, self.private[0],
                   self.policy["semantic_identity"], selected)


if __name__ == "__main__":
    unittest.main()

"""Test fixed budgets, input isolation, and sealed scalar term replay."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from validation.bounded_candidate_search import evaluator as ev
from validation.bounded_candidate_search import experiment as exp

FIRST = b'["add",["x"],["const",0]]'
X = b'["x"]'
ZERO = b'["const",0]'
PUBLIC = ((5, 1), (0xffffffff, 3))
PRIVATE = ((17, 2), (0, 0), (0x80000000, 1))


def read(path):
    return json.loads(path.read_bytes())


def snapshot(root):
    return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}


class BoundedCandidateSearchTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.root = self.directory / "trial"

    def freeze(self, **overrides):
        args = dict(task="identity", first=FIRST, public=PUBLIC, private=PRIVATE,
                    attempts=3, feedback=3)
        return exp.Experiment.freeze(self.root, **(args | overrides))

    def test_evaluator_source_drift_is_refused_and_recorded(self):
        # Change a separate copy of the evaluator, not the shared source.
        package = self.directory / "isolated"
        package.mkdir()
        for module in (ev, exp):
            shutil.copyfile(module.__file__, package / Path(module.__file__).name)
        program = """
from pathlib import Path
from isolated import evaluator as ev
from isolated.experiment import Experiment, Refused

trial = Experiment.freeze('trial', task='identity', first=b'["x"]', public=[(0, 0)],
                          private=[(1, 0)], attempts=2, feedback=2)
trial.submit(b'["const",0]')
source = Path(ev.__file__)
source.write_bytes(source.read_bytes() + b'\\n# changed evaluator\\n')
try:
    trial.finalize()
except Refused as exc:
    if str(exc) != 'contract_drift':
        raise
else:
    raise AssertionError('Changed evaluator was accepted')
"""
        subprocess.run([sys.executable, "-c", program], cwd=self.directory, check=True, capture_output=True)
        refusals = list(self.root.glob("refusal-*.json"))
        self.assertEqual(len(refusals), 1)
        self.assertEqual(read(refusals[0]), {
            "stage": "final", "component": "evaluator", "expected": ev.identities()["evaluator"],
            "observed": ev.digest((package / "evaluator.py").read_bytes()),
        })
        self.assertFalse((self.root / "seal.json").exists())
        self.assertFalse((self.root / "report.json").exists())

    def test_repeated_proposal_charges_attempt_and_feedback(self):
        trial = self.freeze()
        candidate_id = ev.digest(X)
        self.assertEqual(trial.submit(X), {
            "attempt": 2, "feedback_charged": True, "status": "passed", "cost": 1,
            "term_sha256": candidate_id,
        })
        alias = b' [ "x" ] '
        self.assertEqual(trial.submit(alias), {
            "attempt": 3, "feedback_charged": True, "status": "duplicate", "term_sha256": candidate_id,
        })
        self.assertEqual(read(self.root / "proposal/attempt-0003.json"), {
            "attempt": 3, "origin": "proposal", "feedback_charged": True, "sha256": ev.digest(alias),
            "bytes": alias.hex(), "byte_count": len(alias),
        })
        with self.assertRaisesRegex(exp.Refused, "^attempt_budget$"):
            trial.submit(ZERO)
        proposal = trial.finalize()["lanes"]["proposal"]
        self.assertEqual(proposal["used"], {"attempts": 3, "feedback": 3, "enumeration": 0})
        self.assertEqual(proposal["final"]["attempt"], 2)

    def test_wrong_cheaper_result_is_not_selected(self):
        trial = self.freeze()
        self.assertEqual(trial.submit(ZERO), {
            "attempt": 2, "feedback_charged": True, "status": "failed", "cost": 1,
            "term_sha256": ev.digest(ZERO), "counterexample": {"input": [5, 1], "expected": 5, "actual": 0},
        })
        score = trial.finalize()["lanes"]["proposal"]
        self.assertEqual(score["first"], score["final"])
        self.assertEqual((score["final"]["attempt"], score["final"]["cost"], score["cost_outcome"]), (1, 3, "tie"))

    def test_valid_improvement_uses_equal_caps_and_replays(self):
        trial = self.freeze()
        self.assertEqual(trial.submit(ZERO)["status"], "failed")
        self.assertEqual(trial.submit(X)["status"], "passed")
        self.assertEqual(trial.enumerate_next()["term_sha256"], ev.digest(ZERO))
        self.assertEqual(trial.enumerate_next()["term_sha256"], ev.digest(X))
        with self.assertRaisesRegex(exp.Refused, "^attempt_budget$"):
            trial.enumerate_next()
        report = trial.finalize()
        self.assertEqual(report["limits"], {"attempts": 3, "feedback": 3})
        first = {"attempt": 1, "term_sha256": ev.digest(FIRST), "cost": 3,
                 "status": "passed", "checked": 3, "failures": 0}
        better = dict(first, attempt=3, term_sha256=ev.digest(X), cost=1)
        for lane, used, final, outcome in (
            ("fixed", (1, 1, 0), first, "tie"),
            ("proposal", (3, 3, 0), better, "win"),
            ("enumeration", (3, 3, 2), better, "win"),
        ):
            self.assertEqual(report["lanes"][lane], {
                "first": first, "final": final, "cost_outcome": outcome,
                "used": dict(zip(("attempts", "feedback", "enumeration"), used)),
            })
        seal = read(self.root / "seal.json")
        self.assertEqual(seal["lanes"]["proposal"]["first"]["bytes"], FIRST.hex())
        self.assertEqual(seal["lanes"]["proposal"]["final"]["bytes"], X.hex())
        before = snapshot(self.root)
        self.assertEqual(exp.Experiment(self.root, trial.identity).replay(), report)
        self.assertEqual(snapshot(self.root), before)

    def test_replay_refuses_changed_capture(self):
        trial = self.freeze()
        trial.submit(X)
        trial.finalize()
        path = self.root / "proposal/attempt-0002.json"
        record = read(path)
        path.unlink()
        path.write_bytes(ev.encode(dict(record, bytes=ZERO.hex(), byte_count=len(ZERO), sha256=ev.digest(ZERO))))
        before = snapshot(self.root)
        with self.assertRaisesRegex(exp.Refused, "^seal_mismatch$"):
            trial.replay()
        self.assertEqual(snapshot(self.root), before)

    def test_private_split_overfit_fails_without_repair_or_witness(self):
        trial = self.freeze(public=((0, 1), (0, 2)))
        private = self.root / "private.json"
        parked = self.directory / "parked.json"
        private.rename(parked)
        public = trial.public_task()
        self.assertEqual(set(public), {"grammar", "goal", "cases", "limits"})
        self.assertEqual(public["cases"], [{"input": [0, 1], "expected": 0}, {"input": [0, 2], "expected": 0}])
        self.assertEqual(trial.submit(ZERO), {
            "attempt": 2, "feedback_charged": True, "status": "passed", "cost": 1,
            "term_sha256": ev.digest(ZERO),
        })
        parked.rename(private)
        report = trial.finalize()
        score = report["lanes"]["proposal"]
        self.assertEqual(score["first"]["status"], "passed")
        self.assertEqual(score["final"], {"attempt": 2, "term_sha256": ev.digest(ZERO), "cost": 1,
                                         "status": "failed", "checked": 3, "failures": 2})
        self.assertEqual(score["cost_outcome"], "ineligible")
        self.assertEqual(trial.replay(), report)
        with self.assertRaisesRegex(exp.Refused, "^already_sealed$"):
            trial.submit(X)
        with self.assertRaisesRegex(exp.Refused, "^already_sealed$"):
            trial.enumerate_next()

    def test_second_final_is_refused_across_handles(self):
        trial = self.freeze()
        other = exp.Experiment(self.root, trial.identity)
        with self.assertRaisesRegex(exp.Refused, "^no_final_report$"):
            other.replay()
        trial.finalize()
        # A second final call must not open the private record.
        (self.root / "private.json").unlink()
        before = snapshot(self.root)
        with self.assertRaisesRegex(exp.Refused, "^already_sealed$"):
            other.finalize()
        self.assertEqual(snapshot(self.root), before)

    def test_private_split_drift_seals_without_a_second_chance(self):
        trial = self.freeze()
        private = self.root / "private.json"
        original = private.read_bytes()
        changed = ev.encode({"cases": [[19, 2]], "seed": None})
        private.unlink()
        private.write_bytes(changed)
        with self.assertRaisesRegex(exp.Refused, "^contract_drift$"):
            trial.finalize()
        self.assertTrue((self.root / "seal.json").is_file())
        self.assertFalse((self.root / "report.json").exists())
        refusals = list(self.root.glob("refusal-*.json"))
        self.assertEqual(len(refusals), 1)
        self.assertEqual(read(refusals[0]), {"stage": "final", "component": "private_split",
                                            "expected": ev.digest(original), "observed": ev.digest(changed)})
        private.write_bytes(original)
        with self.assertRaisesRegex(exp.Refused, "^already_sealed$"):
            trial.finalize()
        with self.assertRaisesRegex(exp.Refused, "^no_final_report$"):
            trial.replay()

    def test_invalid_proposals_and_enum_duplicates_use_their_budgets(self):
        trial = self.freeze(first=X, feedback=2, enumeration_seed=1)
        self.assertEqual(trial.submit(b'["const",true]'), {
            "attempt": 2, "feedback_charged": True, "status": "invalid", "reason": "constant_type",
        })
        self.assertEqual(trial.submit(ZERO), {"attempt": 3, "feedback_charged": False, "status": "not_checked"})
        self.assertEqual(trial.enumerate_next(), {
            "attempt": 2, "feedback_charged": True, "status": "duplicate", "term_sha256": ev.digest(X),
        })
        self.assertEqual(trial.enumerate_next(), {"attempt": 3, "feedback_charged": False, "status": "not_checked"})
        report = trial.finalize()
        self.assertEqual(report["lanes"]["enumeration"]["used"], {"attempts": 3, "feedback": 2, "enumeration": 2})
        self.assertEqual(report["lanes"]["proposal"]["used"], {"attempts": 3, "feedback": 2, "enumeration": 0})

    def test_split_is_disjoint_and_terms_use_wrapping_words(self):
        with self.assertRaisesRegex(exp.Refused, "^overlapping_split$"):
            self.freeze(private=(PUBLIC[0],))
        self.assertFalse(self.root.exists())
        seed = bytes(32)
        private = exp.private_cases(PUBLIC, seed, count=3)
        self.assertEqual(exp.private_cases(PUBLIC, seed, count=3), private)
        self.assertFalse(set(PUBLIC) & set(private))
        code, cost, _ = ev.compile_term(b'["sub",["mul",["x"],["const",2]],["y"]]')
        self.assertEqual(cost, 7)
        self.assertEqual(ev.execute(code, 0x80000000, 1), 0xffffffff)
        for raw in (b'["const",4294967296]', b'["const",-1]', b'["x",0]', b'["eval",["x"]]'):
            with self.subTest(raw=raw), self.assertRaises(ev.InvalidTerm):
                ev.compile_term(raw)


if __name__ == "__main__":
    unittest.main()

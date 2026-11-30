import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest


PILOT = Path(__file__).resolve().parents[1] / "validation" / "rewrite_discovery"
SPEC = importlib.util.spec_from_file_location("rewrite_discovery", PILOT / "run.py")
run = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(run)


class RewriteDiscoveryTest(unittest.TestCase):
    def setUp(self):
        self.manifest, self.ids = run.load(PILOT / "experiment.json", PILOT / "freeze.json")

    def test_drift_and_structural_overlap(self):
        with tempfile.TemporaryDirectory() as tmp:
            path, lock = (Path(tmp) / name for name in ("experiment.json", "freeze.json"))
            self.manifest["inferred_rules"] = []
            path.write_text(json.dumps(self.manifest))
            with self.assertRaisesRegex(run.Refused, "freeze-drift"):
                run.load(path, PILOT / "freeze.json")
            # A new lock does not excuse a renamed, commuted training family.
            self.manifest["holdout"]["renamed"] = ["xor", ["xor", "b", "a"], "b"]
            path.write_text(json.dumps(self.manifest))
            lock.write_text(json.dumps({**self.ids, "manifest": run.sha(path.read_bytes())}))
            with self.assertRaisesRegex(run.Refused, "family-overlap"):
                run.load(path, lock)

    def test_discovery_reproduces_rules_from_training(self):
        result = run.discover(self.manifest["training"], self.manifest["discovery"])
        self.assertEqual(result["status"], "ok")
        self.assertEqual(result["rules"], self.manifest["inferred_rules"])
        bounded = run.discover(self.manifest["training"], {**self.manifest["discovery"], "pairs": 0})
        self.assertEqual(bounded["status"], "bounded")
        self.assertFalse(bounded["rules"])

    def test_fail_closed_scoring(self):
        def row(verdict, cost=1, transform="ok", unchanged=False):
            return {"check": {"verdict": verdict} if verdict else None, "candidate_cost": cost,
                    "source_cost": 5, "transform": {"status": transform}, "unchanged": unchanged}

        baseline = row("verified", cost=5, unchanged=True)
        for candidate, expected in [
            (row("verified"), "checked-win"), (baseline, "unchanged"),
            (row("refuted"), "refuted"), (row("bounded"), "bounded"),
            (row("verified", transform="bounded"), "bounded"),
            (row(None, transform="missing"), "unverified"),
            (row("unverified"), "unverified"),
        ]:
            self.assertEqual(run.outcome(candidate, baseline), expected)
        self.assertEqual(run.outcome(row("verified"), row(None)), "baseline-unverified")
        self.assertEqual(run.outcome(row("verified"), row("bounded")), "baseline-bounded")

    def test_missing_tools_keep_denominator(self):
        tools = {name: {"resolved": name, "status": "missing"} for name in self.manifest["tools"]}
        result = run.evaluate(self.manifest, self.ids, tools)
        self.assertEqual(result["denominator"], {"cases": 4, "cells": 16})
        self.assertTrue(all(counts == {"unverified": 4} for counts in result["totals"].values()))
        self.assertFalse(any(control["matched"] for control in result["controls"].values()))

    def test_retained_evidence(self):
        result = json.loads((PILOT / "receipt.json").read_text())
        self.assertEqual(result["schema"], 1)
        self.assertEqual(result["identities"], self.ids)
        self.assertEqual(result["manifest"], self.manifest)
        self.assertEqual(result["denominator"], {"cases": 4, "cells": 16})
        self.assertEqual(result["totals"]["inferred-egglog"], {"checked-win": 2, "unchanged": 1, "tie": 1})
        self.assertTrue(all(control["matched"] for control in result["controls"].values()))
        self.assertEqual(result["controls"]["wrong-rule"]["row"]["check"]["verdict"], "refuted")
        no_tool = result["controls"]["no-tool"]["row"]["check"]
        self.assertEqual(no_tool["verdict"], "unverified")
        self.assertTrue(all(d["status"] == "disabled-control" for d in no_tool["directions"].values()))
        for case in result["cases"].values():
            self.assertEqual(set(case["rows"]), set(self.manifest["strategies"]))
            for row in case["rows"].values():
                for item in (row["source"], row["candidate_module"]):
                    self.assertEqual(item["sha256"], hashlib.sha256(item["llvm"].encode()).hexdigest())
                directions = row["check"]["directions"]
                self.assertEqual(directions["forward"]["argv"][-2:], ["source.ll", "candidate.ll"])
                self.assertEqual(directions["reverse"]["argv"][-2:], ["candidate.ll", "source.ll"])
                self.assertTrue(all(run.checker_status(d) == "verified" for d in directions.values()))

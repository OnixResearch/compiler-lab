"""Check that LLVM pipeline replay preserves the saved receipt."""

import copy
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from validation.llvm_pipelines.run import replay_checks


LANE = Path(__file__).resolve().parents[1] / "validation" / "llvm_pipelines"


class ReplayPathTests(unittest.TestCase):
    # r[verify pipeline_replay.reference]
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        lane = self.root / "validation" / "llvm_pipelines"
        lane.mkdir(parents=True)
        self.runner = shutil.copy(LANE / "run.py", lane)
        shutil.copy(LANE / "function_extent.py", lane)
        self.reference = lane / "receipt.json"
        shutil.copyfile(LANE / "receipt.json", self.reference)
        self.work = self.root / "runs" / "llvm-pipelines"
        self.work.mkdir(parents=True)
        self.marker = self.work / "prior-run"
        self.marker.write_text("keep")

    def assert_refusal(self, reference, reason, out=None):
        before = hashlib.sha256(reference.read_bytes()).digest()
        argv = [sys.executable, "-B", self.runner, "--replay", reference.relative_to(self.root)]
        if out is not None:
            argv.extend(["--out", out])
        run = subprocess.run(argv, cwd=self.root, capture_output=True, text=True, timeout=10)
        self.assertNotEqual(run.returncode, 0)
        self.assertIn(reason, run.stderr)
        self.assertEqual(hashlib.sha256(reference.read_bytes()).digest(), before)
        self.assertEqual(self.marker.read_text(), "keep")

    def test_default_and_output_aliases(self):
        symbolic = self.root / "symbolic.json"
        symbolic.symlink_to(self.reference)
        hard = self.root / "hard.json"
        os.link(self.reference, hard)
        relative = Path("validation/../validation/llvm_pipelines/receipt.json")
        for out in (None, relative, symbolic, hard):
            with self.subTest(out=out):
                self.assert_refusal(self.reference, "distinct --out", out)

    def test_paths_removed_by_cleanup(self):
        inside = self.work / "saved.json"
        shutil.copyfile(self.reference, inside)
        alias = self.root / "saved-link.json"
        alias.symlink_to(inside)
        link_in_work = self.work / "external.json"
        link_in_work.symlink_to(self.reference)
        chain = self.root / "external-link.json"
        chain.symlink_to(link_in_work)
        out = self.root / "fresh.json"
        for path in (inside, alias, link_in_work, chain):
            with self.subTest(reference=path):
                self.assert_refusal(path, "outside the work directory", out)
                self.assertFalse(out.exists())

    def test_unreadable_receipt_stops_before_cleanup(self):
        self.reference.write_text("{truncated")
        out = self.root / "fresh.json"
        self.assert_refusal(self.reference, "Cannot use --replay", out)
        self.assertFalse(out.exists())


class ReplayComparisonTests(unittest.TestCase):
    # r[verify pipeline_replay.comparison]
    def test_held_out_observations_but_not_elapsed_times_determine_agreement(self):
        reference = json.loads((LANE / "receipt.json").read_bytes())
        fresh = copy.deepcopy(reference)
        fresh["times"]["identity"]["opt_seconds"] += 1
        fresh["held_out"]["times"]["identity"]["opt_seconds"] += 1
        self.assertTrue(all(replay_checks(reference, fresh).values()))
        fresh["held_out"]["input"]["sha256"] = "0" * 64
        self.assertFalse(replay_checks(reference, fresh)["held_out"])
        fresh["held_out"] = None
        self.assertFalse(replay_checks(reference, fresh)["held_out"])

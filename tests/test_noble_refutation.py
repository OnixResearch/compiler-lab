"""Check the evidence that can refute the Noble wrong fold."""

import json
from pathlib import Path
import tempfile
import unittest

from validation.egglog_noble.run import checker_refuted, read_pair_report


class NobleRefutation(unittest.TestCase):
    # r[verify validation.noble_refutation]
    def test_a_pair_failure_alone_is_not_a_checker_refutation(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            for outcome, checker, exit_code, accepted in [
                ("fail", None, 1, False),             # A concrete disagreement without Alive2.
                ("unverified", "unproved", 1, False),
                ("pass", "sound", 0, False),
                ("pass", "refuted", 0, False),        # A declared control, not this request.
                ("fail", "refuted", 2, False),        # A command error, not a completed check.
                ("fail", "refuted", 1, True),
            ]:
                with self.subTest(outcome=outcome, checker=checker, exit=exit_code):
                    report = {"outcome": outcome, "detail": "The checker refuted the relation."}
                    if checker is not None:
                        report["checker"] = {"outcome": checker}
                    path.write_text(json.dumps(report))
                    pair = {**read_pair_report(path), "exit": exit_code}
                    self.assertEqual(checker_refuted(pair), accepted)

    def test_absent_and_malformed_reports_do_not_supply_a_verdict(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            for raw, status in [(None, "missing_report"), (b'{"outcome":"fail",', "invalid_report"),
                                (b'{"outcome":"fail","checker":"refuted"}', "invalid_report")]:
                with self.subTest(raw=raw):
                    if raw is not None:
                        path.write_bytes(raw)
                    pair = {**read_pair_report(path), "exit": 1}
                    self.assertEqual(pair["status"], status)
                    self.assertIsNone(pair["checker_outcome"])
                    self.assertFalse(checker_refuted(pair))

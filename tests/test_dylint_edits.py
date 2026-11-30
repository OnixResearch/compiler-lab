"""Regression tests for the Dylint single-edit gate."""

import hashlib
import importlib.util
from pathlib import Path
import unittest

LANE = Path(__file__).resolve().parents[1] / "validation/dylint"
spec = importlib.util.spec_from_file_location("dylint_runner", LANE / "run.py")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class EditGateTest(unittest.TestCase):
    def setUp(self):
        self.name = "src/main.rs"
        self.source = (LANE / "fixtures" / self.name).read_bytes()
        self.identity = hashlib.sha256(self.source).hexdigest()
        # The recorded manual_answer edit in the frozen fixture.
        self.edit = {
            "replacement": "42", "applicability": "MachineApplicable",
            "span": {"byte_start": 4873, "byte_end": 4879, "file_name": self.name},
        }
        self.finding = {"suggestions": [self.edit]}

    def apply(self, data):
        return runner.apply_suggestion(data, self.finding, self.identity, self.name)

    def test_recorded_manual_edit(self):
        text, error = self.apply(self.source)
        self.assertIsNone(error)
        span = self.edit["span"]
        start, end = span["byte_start"], span["byte_end"]
        self.assertEqual(self.source[start:end], b"41 + 1")
        self.assertEqual(text.encode(), self.source[:start] + b"42" + self.source[end:])

    def test_changed_suffix(self):
        self.assertEqual(self.apply(self.source + b"// changed\n"), (None, "stale-source"))

    def test_other_file(self):
        self.edit["span"]["file_name"] = "elsewhere/main.rs"
        self.assertEqual(self.apply(self.source), (None, "wrong-file"))

    def test_applicability(self):
        self.edit["applicability"] = "MaybeIncorrect"
        self.assertEqual(self.apply(self.source), (None, "not-machine-applicable"))

    def test_edit_count(self):
        self.finding["suggestions"] = []
        self.assertEqual(self.apply(self.source), (None, "missing"))
        self.finding["suggestions"] = [self.edit, self.edit]
        self.assertEqual(self.apply(self.source), (None, "ambiguous"))

    def test_bad_ranges(self):
        for start, end in [(False, 1), (-1, 0), (1, 0), (0, len(self.source) + 1)]:
            with self.subTest(start=start, end=end):
                self.edit["span"].update(byte_start=start, byte_end=end)
                self.assertEqual(self.apply(self.source), (None, "unmappable"))

    def test_empty_edit_inside_utf8_character(self):
        data = "café".encode()
        self.identity = hashlib.sha256(data).hexdigest()
        self.edit["span"].update(byte_start=4, byte_end=4)
        self.edit["replacement"] = ""
        self.assertEqual(self.apply(data), (None, "invalid-utf8"))

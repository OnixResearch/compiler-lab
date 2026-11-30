"""Incomplete callbacks must not count as numeric disagreements."""

import json
from pathlib import Path
import unittest

from validation.abi_cafe.float_records.observations import compare_trace


class FloatTraceTest(unittest.TestCase):
    def setUp(self):
        path = Path(__file__).resolve().parents[1] / "validation/abi_cafe/float_records/profile.json"
        self.manifest = json.loads(path.read_text())
        self.events = []
        for func, name in enumerate(self.manifest["functions"]):
            call = self.manifest["calls"][name]
            for side in ("caller", "callee"):
                self.events.append({"info": "func", "id": side, "func": func})
                for idx, word in enumerate(call["argument"] + call["return"]):
                    raw = list(bytes.fromhex(word)[::-1])
                    self.events.append({"info": "val", "id": side, "val": idx, "bytes": raw})
        self.events.append({"info": "done"})
        # A genuine difference must not hide a protocol error.
        self.events[1]["bytes"][0] ^= 1

    def assertIncomplete(self, events):
        text = "\n".join(map(json.dumps, events)) + "\n"
        result = compare_trace(text, self.manifest)
        self.assertEqual(result["status"], "incomplete")
        self.assertTrue(result["detail"])

    def test_truncation_with_or_without_done(self):
        self.assertIncomplete(self.events[:-1])
        self.assertIncomplete(self.events[:-2] + self.events[-1:])

    def test_duplicate_callbacks(self):
        for idx in (0, 1, len(self.events) - 1):
            with self.subTest(event=self.events[idx]):
                self.assertIncomplete(self.events[:idx + 1] + self.events[idx:])

    def test_boolean_is_not_a_byte(self):
        self.events[1]["bytes"][0] = False
        self.assertIncomplete(self.events)

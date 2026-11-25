"""Unit tests for the Soteria lane outcome classes."""

import importlib.util
from pathlib import Path
import unittest

SCRIPT = Path(__file__).resolve().parent.parent / "validation/soteria/run.py"


def load():
    spec = importlib.util.spec_from_file_location("soteria_run", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class OutcomeClassTest(unittest.TestCase):
    def setUp(self):
        self.runner = load()
        self.empty = {
            "unsupported": [],
            "skipped": [],
            "exhausted": [],
            "missing": [],
        }

    def test_twelve_named_laws_are_required(self):
        self.assertEqual(len(self.runner.EXPECTED_LAWS), 12)
        self.assertEqual(len(set(self.runner.EXPECTED_LAWS)), 12)

    def test_a_complete_run_passes(self):
        self.assertEqual(
            self.runner.run_outcome(0, 12, 12, self.empty), "pass"
        )

    def test_an_unsupported_marker_is_distinct(self):
        coverage = dict(self.empty, unsupported=["error: unsupported feature"])
        self.assertEqual(
            self.runner.run_outcome(0, 12, 12, coverage), "unsupported"
        )

    def test_resource_exhaustion_is_distinct(self):
        coverage = dict(self.empty, exhausted=["out of memory"])
        self.assertEqual(
            self.runner.run_outcome(0, 12, 12, coverage), "exhausted"
        )

    def test_a_skipped_test_is_partial(self):
        coverage = dict(self.empty, skipped=["1 test skipped"])
        self.assertEqual(
            self.runner.run_outcome(0, 12, 12, coverage), "partial"
        )

    def test_a_missing_law_is_partial(self):
        coverage = dict(
            self.empty, missing=["soteria::id_ord_map::lawful_roundtrip"]
        )
        self.assertEqual(
            self.runner.run_outcome(0, 12, 12, coverage), "partial"
        )

    def test_too_few_proofs_are_partial(self):
        self.assertEqual(
            self.runner.run_outcome(0, 11, 12, self.empty), "partial"
        )

    def test_a_nonzero_exit_fails(self):
        self.assertEqual(
            self.runner.run_outcome(1, 12, 12, self.empty), "failed"
        )

    def test_missing_names_are_derived_from_the_output(self):
        coverage = self.runner.output_coverage(
            "soteria::id_ord_map::lawful_roundtrip: done",
            ["soteria::id_ord_map::lawful_roundtrip", "soteria::id_hash_map::lawful_roundtrip"],
        )
        self.assertEqual(
            coverage["missing"], ["soteria::id_hash_map::lawful_roundtrip"]
        )

    def test_the_frozen_bounds_must_match(self):
        text = (
            "pub(crate) const SEQ_OPS: usize = 3;\n"
            "pub(crate) const TRI_SEQ_OPS: usize = 2;\n"
            "pub(crate) const SEQ_KEYS: u8 = 2;\n"
        )
        self.assertEqual(self.runner.missing_bounds(text), [])
        changed = text.replace("SEQ_OPS: usize = 3", "SEQ_OPS: usize = 4")
        self.assertEqual(
            self.runner.missing_bounds(changed),
            ["pub(crate) const SEQ_OPS: usize = 3;"],
        )

    def test_the_harness_digest_tracks_every_file(self):
        first = self.runner.harness_digest({"a.rs": b"x", "b.rs": b"y"})
        same = self.runner.harness_digest({"b.rs": b"y", "a.rs": b"x"})
        changed = self.runner.harness_digest({"a.rs": b"x", "b.rs": b"z"})
        self.assertEqual(first, same)
        self.assertNotEqual(first, changed)


if __name__ == "__main__":
    unittest.main()

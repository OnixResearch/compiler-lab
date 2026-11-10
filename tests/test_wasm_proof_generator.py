"""Check the residue decisions in the generated WasmCert proof."""

import importlib.util
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "wasm_proof_check", ROOT / "src/validation/wasm_proof/check.py"
)
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)


def loop_case(limit):
    return {"steps": [{"kind": "loop", "limit": limit, "op": "add", "immediate": 0}]}


class CountLemmaTests(unittest.TestCase):
    def test_every_residue_receives_one_decision(self):
        lemma = CHECK.count_lemma(6)
        decisions = [
            int(index)
            for index in re.findall(r"destruct \(Z\.eq_dec .*?%Z (\d+)\)", lemma)
        ]
        self.assertEqual(decisions, [5, 4, 3, 2, 1, 0])
        self.assertEqual(lemma.count("Z.eq_dec"), 6)

    def test_the_lemma_leaves_the_disjunction_to_a_bound(self):
        lemma = CHECK.count_lemma(4)
        self.assertNotIn("by lia", lemma)
        self.assertIn("exfalso. lia.", lemma)
        self.assertEqual(len(re.findall(r"rewrite H;", lemma)), 4)

    def test_a_single_residue_needs_no_disjunction_step(self):
        lemma = CHECK.count_lemma(1)
        self.assertIn("as [H|N0]; [rewrite H; reflexivity|].", lemma)
        self.assertNotIn("right", lemma)


class DestructPatternTests(unittest.TestCase):
    def test_the_nested_pattern_names_one_leaf_per_residue(self):
        self.assertEqual(CHECK.nested_pattern(1), "H")
        self.assertEqual(CHECK.nested_pattern(3), "[H|[H|H]]")
        self.assertEqual(CHECK.nested_pattern(5), "[H|[H|[H|[H|H]]]]")

    def test_the_theorem_destructs_the_count_lemma_nested(self):
        source = CHECK.proof_source(loop_case(4), b"\x00asm\x01\x00\x00\x00", 256)
        self.assertIn("destruct (count_5 y) as [H|[H|[H|[H|H]]]].", source)


if __name__ == "__main__":
    unittest.main()

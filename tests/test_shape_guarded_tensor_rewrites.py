"""Check the bounded tensor rewrite recipe and its negative controls."""

from dataclasses import replace
from pathlib import Path
import shutil
import tempfile
import unittest

from validation.shape_guarded_tensor_rewrites import run

exp = run.exp
PAD = run.reference.SENTINEL
CC = shutil.which("cc")


def rectangular():
    case = run.fixture(exp.PRODUCT)
    return replace(case, a_words=(1, 2, 3, PAD, PAD, 4, 5, 6, PAD, PAD),
                   b_words=(7, 8, 9, 10, PAD, PAD, 11, 12, 13, 14, PAD, PAD, 15, 16, 17, 18, PAD, PAD))


class ShapeGuardedTensorTests(unittest.TestCase):
    def test_rectangular_padded_product_maps_and_costs(self):
        admission = exp.admit(rectangular())
        self.assertEqual(admission.source.layout.shape, (4, 2))
        self.assertEqual(admission.source.layout.strides, (1, 5))
        self.assertEqual(admission.extracted.args[0].layout.strides, (1, 6))
        self.assertEqual(admission.extracted.args[1].layout.strides, (1, 5))
        self.assertEqual(admission.case.out.strides, (5, 1))
        expected = exp.wide_output(admission)
        self.assertEqual(expected, [74, 173, PAD, PAD, PAD, 80, 188, PAD, PAD, PAD,
                                    86, 203, PAD, PAD, PAD, 92, 218, PAD, PAD, PAD])
        baseline = exp.check_plan(admission, admission.identity, expected)
        rewrite = exp.check_plan(admission, admission.rewrite, expected)
        for result in (baseline, rewrite):
            self.assertEqual(result["output"], expected)
            self.assertEqual(result["output_write_words"], [0, 1, 5, 6, 10, 11, 15, 16])
            self.assertEqual(result["cost"]["macs"], 24)
        self.assertEqual((baseline["cost"]["scratch_bytes"], baseline["cost"]["copy_bytes"]), (40, 32))
        self.assertEqual((rewrite["cost"]["scratch_bytes"], rewrite["cost"]["copy_bytes"]), (0, 0))
        self.assertEqual(exp.compare_cost(baseline["cost"], rewrite["cost"]), "win")
        self.assertEqual(exp.compare_cost(rewrite["cost"], baseline["cost"]), "loss")

    def test_full_wrapping_dot_allows_reorder_but_not_duplicate_or_missing_term(self):
        case = run.fixture(exp.PRODUCT, 1, 1, 2)
        case = replace(case, a_words=(0xffffffff, 0x80000000, PAD, PAD), b_words=(0xffffffff, PAD, PAD, 2, PAD, PAD))
        admission = exp.admit(case)
        expected = exp.wide_output(admission)
        self.assertEqual(expected, [1, PAD, PAD, PAD])
        stage = admission.rewrite[0]
        reorder = (replace(stage, terms=(1, 0)),)
        self.assertEqual(exp.check_plan(admission, reorder, expected)["output"], expected)
        for terms in ((0, 0), (0,)):
            with self.subTest(terms=terms), self.assertRaises(exp.Refusal) as caught:
                exp.check_plan(admission, (replace(stage, terms=terms),), expected)
            self.assertEqual((caught.exception.outcome, caught.exception.reason), ("invalid", "incomplete_dot"))

    def test_double_transpose_view_and_identity_tie_at_bounds(self):
        case = run.fixture(exp.DOUBLE, 16, 15, 14, max_stride=True)
        admission = exp.admit(case)
        self.assertEqual(admission.source.layout, admission.extracted.layout)
        self.assertEqual(admission.source.args[0].layout.shape, (14, 16))
        self.assertEqual(admission.source.args[0].layout.strides, (1, 64))
        self.assertEqual(admission.extracted.op, "input")
        self.assertNotEqual(admission.extracted.layout.owner, case.out.owner)
        expected = exp.wide_output(admission)
        a = exp.check_plan(admission, admission.identity, expected)
        b = exp.check_plan(admission, admission.rewrite, expected)
        self.assertEqual(a["output"][:64], list(case.a_words[:64]))
        self.assertEqual(a["cost"]["copy_bytes"], 16 * 14 * 4)
        self.assertEqual(exp.compare_cost(a["cost"], b["cost"]), "tie")

    def test_all_controls_refuse_without_equality_or_cost(self):
        for name, *args in run.controls(rectangular()):
            with self.subTest(control=name):
                record = run.run_control(*args)
                self.assertTrue(record["matched"], record)
                self.assertEqual(record["stage"], "rewrite_schedule" if args[2] else "guards")
                self.assertEqual(record["admitted_rules"], [])
                self.assertNotIn("cost", record)

    def test_wrong_map_refuses_even_when_all_products_are_zero(self):
        case = rectangular()
        case = replace(case, a_words=(0,) * case.a.words, b_words=(0,) * case.b.words)
        _, *control = run.controls(case)[0]
        result = run.run_control(*control)
        self.assertTrue(result["matched"])
        self.assertEqual(result["reason"], "wrong_map")

    def test_nonlogical_word_comparison_is_independent_of_logical_results(self):
        admission = exp.admit(rectangular())
        expected = exp.wide_output(admission)
        actual = list(expected)
        actual[-1] ^= 1
        with self.assertRaises(exp.Refusal) as caught:
            exp.check_output(admission.case.out, actual, expected, "Test")
        self.assertEqual((caught.exception.outcome, caught.exception.reason), ("numerical_mismatch", "padding_value"))

    def test_no_cost_when_native_compiler_is_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            result = run.run_case(rectangular(), None, Path(directory))
        self.assertEqual((result["outcome"], result["stage"]), ("unavailable", "identity_native"))
        self.assertEqual(result["admitted_rules"], [])
        self.assertNotIn("cost", result)

    @unittest.skipUnless(CC, "A native C11 compiler is required.")
    def test_native_identity_and_rewrite_match_full_reference(self):
        for case in (rectangular(), run.fixture(exp.DOUBLE)):
            with self.subTest(rule=case.rule), tempfile.TemporaryDirectory() as temp:
                directory = Path(temp)
                result = run.run_case(case, CC, directory)
                self.assertEqual(result["outcome"], "valid", result)
                self.assertEqual(result["admitted_rules"], [case.rule])
                for name in ("identity", "rewrite"):
                    plan = result["plans"][name]
                    self.assertEqual(plan["interpreter"]["output"], result["reference_output"])
                    self.assertEqual(plan["native_output"], result["reference_output"])
                    self.assertTrue((directory.parent / plan["native_source"]).is_file())


if __name__ == "__main__":
    unittest.main()

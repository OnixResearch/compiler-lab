"""Exercise scalar library accounting, import, expansion, and proof identity."""

from copy import deepcopy
from pathlib import Path
import tempfile
import unittest

from validation.scalar_library import model, producers, proof, run


class ScalarLibraryTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)

    def test_frozen_holdout_and_accounting_controls(self):
        self.assertFalse({e["family"] for e in run.training()} & {e["family"] for e in run.holdout()})
        report = run.run(self.root / "first")
        run.run(self.root / "second")
        self.assertEqual((self.root / "first/report.json").read_bytes(),
                         (self.root / "second/report.json").read_bytes())
        baseline = report["comparisons"]["no-library"]["holdout"]
        repeat = report["controls"]["fixed-repeat"]
        self.assertEqual(repeat["split_sha256"], baseline["split_sha256"])
        self.assertEqual(repeat["baseline_bytes"], baseline["total_bytes"])
        self.assertEqual(repeat["definition_bytes"], 41)
        self.assertEqual(repeat["bytes_saved"], 94)
        self.assertTrue(repeat["checked_win"])
        self.assertFalse(repeat["learning_credit"])
        for row in repeat["programs"]:
            self.assertEqual(row["semantic"], "exact")
            self.assertEqual(row["expanded"], row["term"])
        self.assertEqual(repeat["total_bytes"], repeat["definition_bytes"] + repeat["program_bytes"])

        expensive = report["controls"]["expensive-helper"]
        self.assertLess(expensive["program_bytes"], expensive["baseline_bytes"])
        self.assertEqual(expensive["cost_outcome"], "loss")
        self.assertEqual(expensive["bytes_saved"], -14)
        self.assertEqual(expensive["checked_total_bytes"], expensive["total_bytes"])
        tie = report["controls"]["tie"]
        self.assertEqual(tie["cost_outcome"], "tie")
        self.assertFalse(tie["checked_win"])

        for name in ("syntax-only", "equation-aware"):
            status = report["comparisons"][name]
            self.assertEqual(status["state"], "unavailable")
            self.assertFalse(status["learning_credit"])
            self.assertNotIn("holdout", status)

    def test_subtraction_and_inconclusive_pair_get_no_credit(self):
        controls = run.controls(run.holdout(), self.root)
        wrong = controls["wrong-subtraction"]
        row = wrong["programs"][0]
        self.assertEqual(row["semantic"], "refuted")
        self.assertEqual(row["pair"]["counterexample"],
                         {"arguments": [0, 1], "source": (1 << 64) - 1, "target": 1})
        self.assertIsNone(wrong["checked_total_bytes"])
        self.assertTrue((self.root / "wrong-subtraction/pair-0/target.ll").is_file())
        pending = controls["inconclusive-pair"]
        self.assertEqual(pending["programs"][0]["semantic"], "inconclusive")
        self.assertIsNone(pending["checked_total_bytes"])
        self.assertFalse(pending["checked_win"])

    def test_scope_substitution_dependency_order_and_prefix_bytes(self):
        d0 = run.helper(("u64Sub", run.P, run.Q), 2)
        d1 = model.Definition((model.WORD,) * 2, model.WORD, (0,), ("call", 0, run.Q, run.P))
        library = model.freeze_library((d0, d1))
        call = ("call", 1, ("call", 0, run.A, run.B), run.B)
        self.assertEqual(model.expand(call, library), ("u64Sub", run.B, ("u64Sub", run.A, run.B)))
        self.assertEqual(model.term_bytes(("call", 1, run.B, run.A)), b"\x13\x01\x02\x11\x01\x11\x00")
        self.assertEqual(model.term_bytes(run.word((1 << 64) - 1)), b"\x10" + b"\xff" * 8)
        with self.assertRaisesRegex(ValueError, "nonpreceding"):
            model.freeze_library((d1, d0))
        with self.assertRaisesRegex(ValueError, "dependency list"):
            model.freeze_library((d0, run.helper(d1.body, 2)))
        with self.assertRaisesRegex(ValueError, "scope"):
            model.freeze_library((run.helper(run.A),))
        with self.assertRaisesRegex(ValueError, "scope"):
            model.expand(run.P, library)
        with self.assertRaisesRegex(ValueError, "arity"):
            model.expand(("call", 1, run.B), library)

    def test_native_result_conversion_does_not_grant_credit(self):
        source = ("u64Sub", run.A, run.B)
        stitch = {"num_abstractions": 1, "abstractions": [
            {"name": "fn_0", "arity": 1, "body": "(u64Sub #0 varB)"}],
            "rewritten": ["(fn_0 varA)"]}
        lib, programs = producers.typed_output(producers.STITCH, model.canonical(stitch), (source,))
        self.assertEqual(lib, (run.helper(("u64Sub", run.P, run.Q), 2),))
        self.assertEqual(programs, (("call", 0, run.A, run.B),))
        stitch["rewritten"] = ["(fn_0 varB)"]
        with self.assertRaisesRegex(ValueError, "changed"):
            producers.typed_output(producers.STITCH, model.canonical(stitch), (source,))

        babble = ("running...\nFinal beam results\nlib l21 =\n"
                  "  λx1 -> u64Shl x1 word3\nin\n  [l21 varA]\ncost diff: 6 -> 7\n")
        source = ("u64Mul", run.A, run.word(8))
        lib, programs = producers.typed_output(producers.BABBLE, babble.encode(), (source,))
        self.assertEqual(producers.native(source, True), "(@ (@ u64Mul varA) word8)")
        self.assertEqual(programs, (("call", 0, run.A),))
        self.assertNotEqual(model.expand(programs[0], lib), source)
        self.assertEqual(model.replay(source, lib), source)
        self.assertEqual(model.replay(source, lib, equation_aware=True), programs[0])
        with self.assertRaisesRegex(ValueError, "Partial"):
            producers.typed_output(producers.BABBLE, babble.replace(" x1 word3", " x1").encode(), (source,))

        script = self.root / "compress"
        script.write_bytes(b"#!/bin/sh\nexit 0\n")
        script.chmod(0o755)
        for pin, detail in (("0" * 64, "digest differs"), (model.sha(script.read_bytes()), "native executable")):
            frozen, status = producers.discover(producers.STITCH, run.training(),
                                                (str(script), pin), self.root / pin)
            self.assertIsNone(frozen)
            self.assertEqual(status["state"], "unavailable")
            self.assertIn(detail, status["detail"])

    def test_nonidentical_raw_savings_are_not_checked_savings(self):
        original = ("u64Add", run.P, run.word(0))
        body = ("u64Mul", original, run.word(8))
        changed_body = ("u64Shl", original, run.word(3))
        library = (run.helper(changed_body),)
        raw = ("u64Mul", ("u64Add", run.A, run.word(0)), run.word(8))
        self.assertEqual(model.expand(("call", 0, run.A), (run.helper(body),)), raw)
        sources = tuple(run.entry(str(i), "proof-control", ("u64Xor", raw, run.word(i))) for i in range(4))
        programs = tuple(model.replay(row["term"], library, equation_aware=True) for row in sources)
        comparison = run.score(sources, library, programs, self.root)
        self.assertGreater(comparison["bytes_saved"], 0)
        self.assertIsNone(comparison["checked_total_bytes"])
        self.assertFalse(comparison["checked_win"])
        self.assertEqual({row["semantic"] for row in comparison["programs"]}, {"inconclusive"})

    def test_pair_receipt_identity(self):
        # Synthetic receipts exercise the reader only. No checker or learning claim uses them.
        source = proof.emit(("u64Add", run.A, run.B))
        target = proof.emit(("u64Add", run.B, run.A))
        req = proof.request()
        bound = proof.identity(req, source, target)
        tool = self.root / "checker"
        for side, data in (("source", source), ("target", target)):
            (self.root / side).mkdir()
            (self.root / side / "module.ll").write_bytes(data)
        (self.root / "request.json").write_bytes(model.canonical(req))
        (self.root / "binding.json").write_bytes(model.canonical(dict(bound, schema=1, profile=proof.PROFILE)))
        report = {"kind": proof.KIND, "schema": 1, "profile": proof.PROFILE,
                  "outcome": "pass", "reasons": [], "binding_sha256": bound["binding_sha256"],
                  "checker": {"outcome": "sound", "tool": str(tool), "directions": [
                      {"direction": direction, "verdict": "correct"} for direction in proof.DIRECTIONS]}}

        def read(receipt=report, code=0, expected_request=req):
            (self.root / "report.json").write_bytes(model.canonical(receipt))
            return proof.receipt_state(self.root, expected_request, source, target, tool, code)

        self.assertEqual(read(), "proved")
        self.assertEqual(read(code=1), "inconclusive")
        self.assertEqual(read(expected_request=dict(req, direction="source-to-target")), "identity-mismatch")
        self.assertEqual(read(dict(report, binding_sha256="0" * 64)), "identity-mismatch")
        self.assertEqual(read(dict(report, replay_of="older")), "identity-mismatch")
        incomplete = deepcopy(report)
        incomplete["checker"]["directions"].pop()
        self.assertEqual(read(incomplete), "identity-mismatch")
        different_tool = deepcopy(report)
        different_tool["checker"]["tool"] = str(self.root / "other")
        self.assertEqual(read(different_tool), "identity-mismatch")
        refuted = deepcopy(report)
        refuted["outcome"] = "fail"
        refuted["checker"]["outcome"] = "refuted"
        refuted["checker"]["directions"][0]["verdict"] = "counterexample_unreproduced"
        self.assertEqual(read(refuted, 1), "refuted")
        (self.root / "target/module.ll").write_bytes(source)
        self.assertEqual(read(), "identity-mismatch")

    def test_llvm_lowering_never_shifts_by_an_invalid_count(self):
        dynamic = proof.emit(("u64Shl", run.A, run.B))
        shifts = [line for line in dynamic.splitlines() if b" = shl i64 " in line]
        self.assertEqual([int(line.split(b", ")[1]) for line in shifts], [1, 2, 4, 8, 16, 32])
        self.assertIn(b"icmp ult i64 %b, 64", dynamic)
        self.assertIn(b"ret i64 0", proof.emit(("u64LShr", run.A, run.word(64))))


if __name__ == "__main__":
    unittest.main()

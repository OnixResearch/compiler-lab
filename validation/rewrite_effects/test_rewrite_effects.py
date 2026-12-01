import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from . import gate, run, value


LAB = Path(os.environ.get("COMPILER_LAB", run.ROOT / "target/debug/compiler-lab")).resolve()


class GuardTests(unittest.TestCase):
    def test_typed_substitution_preserves_context(self):
        request, _ = run.control("pure")
        before, after = run.xor(7), run.xor(19)
        request["original"]["steps"] = [before, *request["original"]["steps"], after]
        request["candidate"]["steps"] = [before, after]
        request["at"] = 1
        checked = gate.inspect(request)
        self.assertEqual(checked["decision"], "value_checked")
        self.assertEqual(checked["binding"], checked["value_check"]["binding"])
        substitution = checked["substitution"]
        self.assertEqual(substitution["bindings"]["x"], substitution["rhs"])
        nodes = checked["signatures"]["original"]["values"]
        self.assertEqual(nodes[substitution["rhs"]]["depends_on"], ["x", "y"])
        self.assertEqual(nodes[substitution["bindings"]["v"]]["depends_on"], ["y"])
        request["at"] = 0
        self.assertEqual(gate.inspect(request)["reason"], "rule_does_not_match")

    def test_value_checker_does_not_use_sample_agreement(self):
        request, _ = run.control("pure")
        request["inputs"] = [[0, 0]]
        request["candidate"]["steps"] = [run.xor(0)]
        self.assertFalse(value.check(request)["equal"])
        request["candidate"]["steps"] = []
        request["original"]["steps"][1]["immediate"] = 1
        self.assertFalse(value.check(request)["equal"])
        self.assertEqual(gate.inspect(request)["reason"], "rule_does_not_match")

    def test_type_and_unknown_effect_refuse_before_value_check(self):
        for name, reason in (("changed-type", "type_changed"),
                             ("unknown-effect", "unknown_signature")):
            request, _ = run.control(name)
            record = gate.inspect(request)
            self.assertEqual(record["reason"], reason)
            self.assertIsNone(record["value_check"])
            self.assertEqual(record["binding"], value.digest(request))
        request, _ = run.control("changed-type")
        self.assertEqual(gate.inspect(request)["signatures"]["candidate"]["output"], "u32")
        request, _ = run.control("unknown-effect")
        sig = gate.inspect(request)["signatures"]["candidate"]
        self.assertNotIn("effects", sig)
        self.assertNotIn("pure", sig)

    def test_index_and_store_operands_are_ordered(self):
        request, _ = run.control("store-order")
        sig = gate.inspect(request)["signatures"]
        for side in sig.values():
            self.assertEqual([(e["kind"], e["region"], e["index"]) for e in side["effects"]],
                             [("load", "input", 1), ("store", "output", 0), ("store", "output", 0)])
            self.assertFalse(side["pure"])
        before = [e["value"] for e in sig["original"]["effects"][1:]]
        after = [e["value"] for e in sig["candidate"]["effects"][1:]]
        self.assertNotEqual(before, after)
        self.assertEqual(sig["original"]["result"], sig["candidate"]["result"])
        request["candidate"]["steps"][0] = {"kind": "load", "index": 0}
        self.assertEqual(gate.inspect(request)["reason"], "memory_effect_changed")
        request["candidate"]["steps"][0]["index"] = 2
        self.assertEqual(gate.inspect(request)["reason"], "unknown_signature")

    def test_read_order_matters_even_with_same_result(self):
        request, _ = run.control("pure")
        buffers = {"input": [8, 8, 13], "output_len": 0}
        for side, indices in (("original", [0, 1, 2]), ("candidate", [1, 0, 2])):
            request[side] = run.term([{"kind": "load", "index": i} for i in indices],
                                     buffers=buffers)
        record = gate.inspect(request)
        self.assertEqual(record["reason"], "memory_effect_changed")
        self.assertEqual(record["signatures"]["original"]["result"],
                         record["signatures"]["candidate"]["result"])

    def test_checksum_follows_each_step_and_tracks_values(self):
        request, _ = run.control("store-order")
        request["original"]["schema"] = 2
        sig = gate.signature(request["original"])
        effects = sig["effects"]
        self.assertEqual([e["kind"] for e in effects],
                         ["load", "checksum", "store", "checksum", "checksum", "store", "checksum",
                          "checksum"])
        checksums = [event for event in effects if event["kind"] == "checksum"]
        for index, event in enumerate(checksums):
            if index:
                self.assertEqual(event["previous"], checksums[index - 1]["value"])
            self.assertEqual(event["accumulator"], sig["accumulators"][index + 1])
            rotated, acc = sig["values"][event["value"]]["args"]
            self.assertEqual(acc, event["accumulator"])
            self.assertEqual(sig["values"][rotated]["bits"], 7)
        request, _ = run.control("checksum-update")
        self.assertIsNone(gate.inspect(request)["value_check"])

    def test_other_profiles_do_not_admit(self):
        request, _ = run.control("pure")
        for side in ("original", "candidate"):
            request[side]["buffers"] = {"input": [], "output_len": 0}
        self.assertEqual(gate.inspect(request)["decision"], "unsupported")
        request, _ = run.control("pure")
        request["rule"] = "unknown"
        self.assertEqual(gate.inspect(request)["decision"], "unsupported")
        request, _ = run.control("pure")
        with tempfile.TemporaryDirectory() as work:
            record = run.check(request, Path(work) / "missing-compiler-lab")
        self.assertEqual(record["decision"], "unavailable")
        self.assertTrue(record["value_check"]["equal"])


@unittest.skipUnless(LAB.is_file(), "The compiler-lab binary is absent.")
class ReplayTests(unittest.TestCase):
    def cli(self, *args):
        return subprocess.run(
            [sys.executable, "-m", "validation.rewrite_effects.run", "--compiler-lab", str(LAB), *args],
            cwd=run.ROOT, capture_output=True, text=True, check=False, timeout=300,
        )

    def test_controls_replay_all_case_words(self):
        with tempfile.TemporaryDirectory() as work:
            for name in run.CONTROLS:
                with self.subTest(control=name):
                    out = Path(work) / f"{name}.json"
                    result = self.cli("--control", name, "--out", str(out))
                    self.assertEqual(result.returncode, 0, result.stderr or result.stdout)
                    record = run.load_json(out)
                    replay = record["replay"]
                    self.assertEqual(record["binding"], replay["binding"])
                    if name in ("store-omission", "store-order"):
                        self.assertTrue(replay["returns_match"])
                        self.assertFalse(replay["outputs_match"])
                        self.assertEqual(replay["original"]["words"][:3], [37, 32, 0])
                        self.assertEqual(replay["candidate"]["words"][:3], [37, 37, 0])
                    elif name == "checksum-update":
                        self.assertFalse(replay["returns_match"])
                        self.assertTrue(replay["outputs_match"])
                        self.assertEqual(replay["original"]["words"][0], 640)
                        self.assertEqual(replay["candidate"]["words"][0], 0)

    def test_recheck_refuses_changed_evidence_and_exact_terms(self):
        with tempfile.TemporaryDirectory() as work:
            out = Path(work) / "pure.json"
            result = self.cli("--control", "pure", "--out", str(out))
            self.assertEqual(result.returncode, 0, result.stderr or result.stdout)
            self.assertEqual(self.cli("--recheck", str(out)).returncode, 0)
            for field in ("value_check", "request"):
                receipt = run.load_json(out)
                if field == "value_check":
                    receipt[field]["equal"] = False
                else:
                    receipt[field]["original"]["steps"][0]["operand"] = "mixed"
                changed = Path(work) / f"changed-{field}.json"
                changed.write_text(json.dumps(receipt), encoding="utf-8")
                result = self.cli("--recheck", str(changed))
                self.assertEqual(result.returncode, 1, result.stderr or result.stdout)


if __name__ == "__main__":
    unittest.main()

"""Check semantic witnesses stay reproducible and expose a wrong branch arm."""

import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "target/debug/compiler-lab"
CC = shutil.which("cc")

CASE = {
    "schema": 1,
    "seed": 5,
    "inputs": [[0, 0]],
    "steps": [
        {
            "kind": "branch",
            "condition": "signed_less",
            "pivot": 9223372036854775808,
            "then_op": "add",
            "else_op": "sub",
            "immediate": 9,
        }
    ],
}

CORRECT_C = """#include <stdint.h>
static int signed_less64(uint64_t left, uint64_t right) {
    const uint64_t sign_bit = UINT64_C(1) << 63;
    return (left ^ sign_bit) < (right ^ sign_bit);
}

/* Signed-less branch: the taken arm adds, and the other arm subtracts. */
uint64_t run(uint64_t x, uint64_t y) {
    uint64_t value = x;
    if (signed_less64(value, y ^ UINT64_C(9223372036854775808))) {
        value += y ^ 9u;
    } else {
        value -= y ^ 9u;
    }
    return value ^ ((y << 17) | (y >> 47));
}
"""

WRONG_C = """#include <stdint.h>
static int signed_less64(uint64_t left, uint64_t right) {
    const uint64_t sign_bit = UINT64_C(1) << 63;
    return (left ^ sign_bit) < (right ^ sign_bit);
}

/* Control defect: the taken arm subtracts instead of adding. */
uint64_t run(uint64_t x, uint64_t y) {
    uint64_t value = x;
    if (signed_less64(value, y ^ UINT64_C(9223372036854775808))) {
        value -= y ^ 9u;
    } else {
        value -= y ^ 9u;
    }
    return value ^ ((y << 17) | (y >> 47));
}
"""

HARNESS = """#include <stdint.h>
#include <stdio.h>
uint64_t run(uint64_t x, uint64_t y);
int main(void) {
    uint64_t x, y;
    while (scanf("%llu %llu", &x, &y) == 2) {
        printf("%llu\\n", run(x, y));
    }
    return 0;
}
"""


class SemanticTraceEvidence(object):
    def __init__(self, directory):
        self.directory = Path(directory)

    def search(self):
        case_path = self.directory / "case.json"
        case_path.write_text(json.dumps(CASE))
        out = self.directory / "run"
        result = subprocess.run(
            [
                str(LAB),
                "validate",
                "semantic-coverage",
                "--case",
                str(case_path),
                "--out",
                str(out),
                "--max-evaluations",
                "256",
            ],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        assert result.returncode == 0, result.stderr
        return out

    def execute(self, source, inputs):
        source_path = self.directory / "candidate.c"
        source_path.write_text(source + "\n" + HARNESS)
        binary = self.directory / "candidate"
        subprocess.run(
            [CC, "-O1", "-o", str(binary), str(source_path)],
            check=True,
            capture_output=True,
        )
        rows = "\n".join(f"{x} {y}" for x, y in inputs)
        result = subprocess.run(
            [str(binary)], input=rows + "\n", capture_output=True, text=True, check=True
        )
        return [int(line) for line in result.stdout.split()]


@unittest.skipUnless(CC, "a C compiler is absent")
class SemanticCoverageTests(unittest.TestCase):
    def report(self, out):
        return json.loads((out / "report.json").read_text())

    def witnesses(self, out):
        return json.loads((out / "witnesses.json").read_text())["witnesses"]

    def test_the_initial_row_misses_the_taken_arm_and_a_witness_reaches_it(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = SemanticTraceEvidence(directory)
            out = evidence.search()
            report = self.report(out)
            self.assertEqual(report["targets"], 2)
            self.assertEqual(report["exercised"], 2)
            self.assertEqual(report["unresolved"], 0)
            self.assertEqual(report["unreachable"], 0)
            self.assertEqual(report["outcome"], "pass")
            witnesses = self.witnesses(out)
            inputs = {tuple(item["input"]) for item in witnesses}
            self.assertIn((0, 0), inputs)
            self.assertGreater(len(inputs), 1)

    def test_a_wrong_branch_arm_diverges_only_on_a_discovered_witness(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = SemanticTraceEvidence(directory)
            out = evidence.search()
            witnesses = self.witnesses(out)
            inputs = [tuple(item["input"]) for item in witnesses]
            expected = [item["result"] for item in witnesses]
            self.assertEqual(evidence.execute(CORRECT_C, inputs), expected)
            self.assertEqual(evidence.execute(WRONG_C, [(0, 0)]), [expected[0]])
            self.assertNotEqual(evidence.execute(WRONG_C, inputs), expected)

    def test_a_retained_search_replays_and_refuses_a_tampered_row(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = SemanticTraceEvidence(directory)
            out = evidence.search()
            replay = Path(directory) / "replay"
            result = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "semantic-coverage",
                    "--replay",
                    str(out),
                    "--out",
                    str(replay),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(self.report(replay)["witnesses"], self.report(out)["witnesses"])
            search = json.loads((out / "semantic.json").read_text())
            search["witnesses"][0]["result"] ^= 1
            (out / "semantic.json").write_text(json.dumps(search))
            refused = Path(directory) / "refused"
            result = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "semantic-coverage",
                    "--replay",
                    str(out),
                    "--out",
                    str(refused),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)

    def test_a_corpus_bundle_replays_from_its_case_and_search(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = SemanticTraceEvidence(directory)
            out = evidence.search()
            corpus = Path(directory) / "corpus"
            corpus.mkdir()
            for name in ("case.json", "semantic.json"):
                shutil.copy(out / name, corpus / name)
            replay = Path(directory) / "replay"
            result = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "semantic-coverage",
                    "--replay",
                    str(corpus),
                    "--out",
                    str(replay),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(self.report(replay)["case_sha256"], self.report(out)["case_sha256"])

    def test_a_changed_case_program_blocks_replay(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = SemanticTraceEvidence(directory)
            out = evidence.search()
            changed = json.loads((out / "case.json").read_text())
            changed["seed"] = 99
            (out / "case.json").write_text(json.dumps(changed))
            replay = Path(directory) / "replay"
            result = subprocess.run(
                [
                    str(LAB),
                    "validate",
                    "semantic-coverage",
                    "--replay",
                    str(out),
                    "--out",
                    str(replay),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("digest", result.stderr)


if __name__ == "__main__":
    unittest.main()

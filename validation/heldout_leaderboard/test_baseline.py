"""Controls for C lowering, Clang policy and complete image accounting."""

import copy
import ctypes
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import baseline


DARWIN = "aarch64-apple-darwin"
LINUX = "aarch64-unknown-linux-gnu"
MASK = (1 << 64) - 1


def scalar_case(schema=1, steps=()):
    return {"schema": schema, "seed": 0, "inputs": [[0, 0]], "steps": list(steps)}


class SourceTests(unittest.TestCase):
    def test_input_vectors_do_not_change_source(self):
        case = scalar_case(steps=[{"kind": "scalar", "op": "add", "immediate": 743}])
        case["inputs"] = [[123456789, 987654321]]
        altered = {**case, "seed": 876543210, "inputs": [[555, 666], [777, 888]]}
        code = baseline.source(case)
        self.assertEqual(code, baseline.source(altered))
        self.assertIn(b"u64 candidate(u64 x, u64 y)", code)
        self.assertIn(b"743ULL", code)
        self.assertNotIn(b"main(", code)

        case["buffers"] = {"input": [1122334455], "output_len": 2}
        case["steps"].extend([{"kind": "load", "index": 0}, {"kind": "store", "index": 1}])
        code = baseline.source(case)
        altered = {**case, "buffers": {"input": [9988776655], "output_len": 2}}
        self.assertEqual(code, baseline.source(altered))
        self.assertIn(b"const u64 *input, u64 *output", code)
        self.assertIn(b"x = input[0];", code)
        self.assertIn(b"output[1] = x;", code)

    def test_unsupported_semantics_fail(self):
        cases = [
            scalar_case(3),
            scalar_case(steps=[{"kind": "scalar", "op": "pop_count", "immediate": 0}]),
            scalar_case(2, [{"kind": "scalar", "op": "unknown", "immediate": 0}]),
            scalar_case(2, [{"kind": "scalar", "op": "add", "immediate": 0, "operand": {"saved": 4}}]),
            scalar_case(2, [{"kind": "branch", "condition": "signed_less", "mask": 1,
                             "pivot": 0, "then_op": "xor", "else_op": "add", "immediate": 0}]),
            scalar_case(steps=[{"kind": "load", "index": 0}]),
            scalar_case(2, [{"kind": "scalar", "op": "add", "immediate": 0, "unknown": True}]),
        ]
        for index, case in enumerate(cases):
            with self.subTest(index=index), self.assertRaises(ValueError):
                baseline.source(case)

    @unittest.skipUnless(shutil.which("clang"), "Local Clang is unavailable")
    def test_observed_buffer_semantics_at_native_entry(self):
        case = scalar_case(2, [
            {"kind": "save", "slot": 0},
            {"kind": "load", "index": 0},
            {"kind": "narrow", "bits": 8, "signed": True, "op": "signed_rem", "immediate": 255,
             "operand": "constant"},
            {"kind": "branch", "condition": "equal", "mask": 127, "pivot": 5, "then_op": "add",
             "else_op": "xor", "immediate": 0, "operand": {"saved": 0}, "select": True},
            {"kind": "loop", "limit": 2, "op": "xor", "immediate": 0, "operand": "first"},
            {"kind": "switch", "cases": [[(-120) & MASK, "add", 2]], "default": ["sub", 0]},
            {"kind": "store", "index": 1},
        ])
        case["buffers"] = {"input": [0x55], "output_len": 2}
        with tempfile.TemporaryDirectory() as folder:
            library_path = Path(folder) / "candidate.so"
            subprocess.run([shutil.which("clang"), "-O2", "-shared", "-fPIC", "-x", "c", "-",
                            "-o", str(library_path)], input=baseline.source(case), check=True, timeout=20)
            library = ctypes.CDLL(str(library_path))
            word = ctypes.c_uint64
            candidate = library.candidate
            candidate.argtypes = [word, word, ctypes.POINTER(word), ctypes.POINTER(word)]
            candidate.restype = word
            output = (word * 2)(MASK, MASK)
            actual = candidate(9, 5, (word * 1)(128), output)
            h = 0
            for x in (9, 128, -128, -119, -120, -113, -113):
                h = (((h << 7) | (h >> 57)) ^ x) & MASK
            self.assertEqual(actual, h ^ (5 << 17))
            self.assertEqual(list(output), [0, (-113) & MASK])


class AssembleTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang"), "Local Clang is unavailable")
    def test_fixed_optimization_single_stdin_unit(self):
        code = baseline.source(scalar_case())
        assembly = baseline.assemble(code, Path(shutil.which("clang")), LINUX,
                                     ["-mcpu=generic", "-O2"], 20)
        self.assertIn(b"candidate:", assembly)
        self.assertNotIn(b"main:", assembly)

    def test_reject_override_and_extra_inputs(self):
        for flags in (["-O0"], ["-O3"], ["-include", "driver.h"], ["@flags"], ["driver.c"],
                      ["-Dcandidate=main"], ["-Xclang", "-O0"], ["--target=x86_64-linux-gnu"],
                      ["-mcpu", "-O0"], ["-fprofile-use=data.profdata"]):
            with self.subTest(flags=flags), self.assertRaisesRegex(ValueError, "compiler flag"):
                baseline.assemble(b"source", Path("/nonexistent/clang"), LINUX, flags, 3)


class ImageTests(unittest.TestCase):
    def setUp(self):
        # RET and an eight-byte inline literal in the same text section.
        self.final = bytes.fromhex("c0035fd68877665544332211")
        self.sha = hashlib.sha256(self.final).hexdigest()
        self.report = {"bytes_sha256": self.sha, "artifact_size": len(self.final)}
        self.inspection = {
            "admitted": True, "entry_at_start": True, "entry": "_candidate", "extra_data": False,
            "relocation_count": 0,
            "sections": [
                {"name": "__text", "kind": "Text", "address": 0, "size": 12, "relocations": []},
                {"name": "__debug_info", "kind": "Debug", "address": 12, "size": 20, "relocations": []},
            ],
            "symbols": [
                {"name": "_candidate", "address": 0, "size": 4, "undefined": False,
                 "section": "Section(SectionIndex(1))"},
            ],
        }
        self.artifact = {"bytes": list(self.final), "code_address": 0x70_0000_0000,
                         "target": DARWIN, "call_convention": "apple_aarch64"}

    def project(self, *, target=DARWIN, abi="apple_aarch64"):
        return baseline.image(self.report, self.inspection, self.artifact, self.final,
                              target=target, abi=abi)

    def test_includes_inline_constants_not_debug_or_symbol_extent(self):
        self.assertEqual(self.project(), {"sha256": self.sha, "bytes": 12})
        self.inspection["entry"] = "candidate"
        self.inspection["symbols"][0]["name"] = "candidate"
        self.artifact.update(target=LINUX, call_convention="system_v")
        self.assertEqual(self.project(target=LINUX, abi="system_v"), {"sha256": self.sha, "bytes": 12})

    def test_undefined_symbol_even_without_relocation(self):
        self.inspection["symbols"].append({"name": "_helper", "undefined": True})
        with self.assertRaisesRegex(ValueError, "external"):
            self.project()

    def test_section_relocation_even_with_zero_summary(self):
        self.inspection["sections"][0]["relocations"] = [{"target": "_helper", "offset": 0}]
        with self.assertRaisesRegex(ValueError, "relocation"):
            self.project()

    def test_separate_runtime_data(self):
        self.inspection["sections"][1]["kind"] = "ReadOnlyData"
        with self.assertRaisesRegex(ValueError, "runtime data"):
            self.project()

    def test_invalid_image_boundaries(self):
        for path, value in (("size", 8), ("address", 4)):
            with self.subTest(field=path):
                saved = copy.deepcopy(self.inspection["sections"][0])
                self.inspection["sections"][0][path] = value
                with self.assertRaises(ValueError):
                    self.project()
                self.inspection["sections"][0] = saved
        self.inspection["sections"].append(dict(self.inspection["sections"][0]))
        with self.assertRaisesRegex(ValueError, "complete text"):
            self.project()

    def test_disagreement_with_artifact_or_report(self):
        expected = self.artifact.copy()
        for key, wrong in (("bytes", [0] * 12), ("code_address", 0x70_0000_0004),
                           ("call_convention", "system_v"), ("target", LINUX)):
            with self.subTest(key=key):
                self.artifact = {**expected, key: wrong}
                with self.assertRaisesRegex(ValueError, "artifact"):
                    self.project()
        self.artifact = expected
        self.report["artifact_size"] -= 4
        with self.assertRaisesRegex(ValueError, "report"):
            self.project()
        self.report["artifact_size"] = len(self.final)
        self.report["bytes_sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "report"):
            self.project()


if __name__ == "__main__":
    unittest.main()

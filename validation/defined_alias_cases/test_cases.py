import shutil
import tempfile
import unittest
from copy import deepcopy
from pathlib import Path

from .cases import (DIRECTED, GEOMETRIES, MAX_INDEX, U64_MAX, access, decode, encode,
                    fixed_cases, generate, geometry, interpret, make_case, relation, validate)
from .emit import harness_source, kernel_source
from .native import IncompleteObservation, score
from .run import CHECK_OUTPUT, check, replay


def wide_case():
    return make_case(12, bytes(range(16)), ((1, 10), (3, 14)), [
        dict(op="xor", value=0x1111111111111111),
        access("store", "a", 1, 8),
        access("load", "b", 8, 1),
        dict(op="xor", value=0x80),
        access("store", "b", 8, 1),
        access("load", "b", 0, 8),
    ], [0x8877665544332211, 0, 0x8877665544332211])


class GeometryTests(unittest.TestCase):
    def test_fixed_layouts_and_strict_access_intersection(self):
        cases = fixed_cases()
        for kind in GEOMETRIES:
            forward, reverse = (geometry(cases[f"{kind}-{order}"]) for order in ("forward", "reverse"))
            self.assertEqual((forward["kind"], reverse["kind"]), (kind, kind))
            self.assertEqual(forward["shared_bytes"], reverse["shared_bytes"])
            self.assertEqual(forward["ranges"]["a"], reverse["ranges"]["b"])
        for kind in ("disjoint", "adjacent"):
            self.assertEqual(geometry(cases[f"{kind}-forward"])["partial_access_witnesses"], [])
        directed = geometry(cases[DIRECTED])
        self.assertEqual(directed["shared_bytes"], 5)
        self.assertEqual(directed["partial_access_witnesses"], [
            dict(store=0, load=1, shared_bytes=2, store_range=[3, 7], load_range=[5, 9]),
        ])
        self.assertEqual(geometry(cases["partial-overlap-reverse"])["partial_access_witnesses"], [
            dict(store=0, load=1, shared_bytes=2, store_range=[5, 9], load_range=[3, 7]),
        ])
        self.assertEqual(relation([2, 8], [2, 7]), ("contained", 5))
        self.assertEqual(relation([2, 8], [3, 8]), ("contained", 5))

    def test_deterministic_generator_and_saved_order(self):
        for kind in GEOMETRIES:
            for reverse in (False, True):
                with self.subTest(kind=kind, reverse=reverse):
                    case = generate(U64_MAX, kind, 128, reverse)
                    self.assertEqual(encode(case), encode(generate(U64_MAX, kind, 128, reverse)))
                    self.assertNotEqual(case["initial"], generate(0, kind, 128, reverse)["initial"])
                    saved = decode(encode(case))
                    self.assertEqual(geometry(saved)["kind"], kind)
                    self.assertEqual(len(interpret(saved)), 128)
                    self.assertEqual([int(row["input"], 16) for row in interpret(saved)], case["inputs"])

    def test_exact_ends_and_invalid_view_extents(self):
        case = fixed_cases()[DIRECTED]
        case["views"]["a"] = dict(base=7, length=8)
        case["instructions"][0]["offset"] = 4
        self.assertEqual(validate(case), case)
        case["instructions"][0]["offset"] = 5
        with self.assertRaisesRegex(ValueError, "exceeds view"):
            validate(case)
        for base, length in ((0, 8), (8, 8), (1, 0), (-1, 8), (True, 8), (MAX_INDEX, 1),
                             (MAX_INDEX + 1, 1), (1, MAX_INDEX)):
            with self.subTest(base=base, length=length):
                case["views"]["a"] = dict(base=base, length=length)
                with self.assertRaises(ValueError):
                    kernel_source(case, "c")
                with self.assertRaises(ValueError):
                    harness_source(case, "rust")

    def test_rejects_unsupported_operations_and_malformed_cases(self):
        for instruction in (access("store", "a", 1, 0), access("store", "a", 1, 3),
                            access("load", "a", MAX_INDEX + 1, 1), access("load", "a", -1, 1),
                            access("load", "a", 8, 1), access("load", "c", 0, 1),
                            access("load", "a", 0, True), dict(op="cast", type="u32*"),
                            dict(op="xor", value=U64_MAX + 1)):
            with self.subTest(instruction=instruction):
                case = fixed_cases()[DIRECTED]
                case["instructions"][0] = instruction
                with self.assertRaises(ValueError):
                    validate(case)
        for key, value in (("initial", "ab" * 7), ("initial", "ab" * 65), ("inputs", []),
                           ("inputs", [0] * 129), ("inputs", [True]), ("instructions", []),
                           ("instructions", [dict(op="xor", value=0)] * 33), ("version", 2),
                           ("generator_version", False)):
            with self.subTest(key=key, value=value):
                case = fixed_cases()[DIRECTED]
                case[key] = value
                with self.assertRaises(ValueError):
                    validate(case)
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            decode('{"version":1,"version":1}')


class ObservationTests(unittest.TestCase):
    def test_oracle_checks_the_entire_allocation_and_resets_between_rows(self):
        rows = interpret(fixed_cases()[DIRECTED])
        self.assertEqual(rows[0]["scalar"], "0000000008074433")
        self.assertEqual(rows[0]["bytes"], "000102112233440708090a0b0c0d0e0f")
        self.assertEqual(rows[1]["scalar"], "000000000807ffff")
        self.assertEqual(rows[0]["bytes"], rows[2]["bytes"])
        self.assertEqual(rows[0]["scalar"], rows[2]["scalar"])
        rows = interpret(wide_case())
        self.assertEqual(rows[0]["scalar"], "0a99667744552233")
        self.assertEqual(rows[0]["bytes"], "000100332255447766990a8b0c0d0e0f")
        self.assertEqual([row["bytes"][22:24] for row in rows], ["8b"] * 3)

    def test_emitters_use_byte_access_and_separate_pointer_arguments(self):
        case = wide_case()
        c = kernel_source(case, "c")
        rust = kernel_source(case, "rust")
        self.assertIn("unsigned char *a, unsigned char *b", c)
        self.assertNotIn("restrict", c)
        self.assertIn("((uint64_t)b[7] << 56)", c)
        self.assertIn("a[8] = (unsigned char)(acc >> 56);", c)
        self.assertIn("a: *mut u8, b: *mut u8", rust)
        self.assertIn("u64::from(b.add(7).read()) << 56", rust)
        self.assertIn("a.add(8).write((acc >> 56) as u8);", rust)
        self.assertNotIn("&", rust)
        self.assertIn("alias_kernel(image + A_BASE, image + B_BASE", harness_source(case, "c"))
        driver = harness_source(case, "rust")
        self.assertIn("let base = image.as_mut_ptr();", driver)
        self.assertLess(driver.index("alias_kernel(base.add(A_BASE), base.add(B_BASE)"), driver.index("&image"))
        for language in ("c", "rust"):
            normal = kernel_source(fixed_cases()[DIRECTED], language)
            stale = kernel_source(fixed_cases()[DIRECTED], language, stale=True)
            write = "a[1] =" if language == "c" else "a.add(1).write"
            first_read = "b[0]" if language == "c" else "b.add(0).read"
            self.assertLess(normal.index(write), normal.index(first_read))
            self.assertLess(stale.index(first_read), stale.index(write))

    def test_strict_output_and_independent_scalar_and_byte_scores(self):
        rows = interpret(fixed_cases()[DIRECTED])
        lines = [f"{row['index']} {row['scalar']} {row['bytes']}\n" for row in rows]
        self.assertEqual(score("".join(lines), rows)["status"], "match")
        for output in ("", "".join(lines[:-1]), "".join(lines) + lines[-1],
                       lines[0] * 2 + lines[2], lines[1] + lines[0] + lines[2],
                       lines[0][:-3] + "\n" + "".join(lines[1:]),
                       lines[0][:-1] + "00\n" + "".join(lines[1:]),
                       "".join(lines).rstrip("\n"), "".join(lines).replace("102", "1g2"),
                       "".join(lines).replace(" 00000000", " 0000000", 1)):
            with self.subTest(output=output):
                with self.assertRaises(IncompleteObservation):
                    score(output, rows)
        scalar_only = score("".join(lines).replace("08074433", "08070605", 1), rows)["rows"][0]
        self.assertFalse(scalar_only["scalar_match"])
        self.assertTrue(scalar_only["bytes_match"])
        self.assertIsNone(scalar_only["first_byte_difference"])
        image_only = score(lines[0][:-3] + "0e\n" + "".join(lines[1:]), rows)["rows"][0]
        self.assertTrue(image_only["scalar_match"])
        self.assertFalse(image_only["bytes_match"])
        self.assertEqual(image_only["first_byte_difference"], dict(offset=15, expected="0f", actual="0e"))


class NativeTests(unittest.TestCase):
    def test_missing_compilers_report_separately_from_mismatches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            missing = str(root / "missing-compiler")
            report = check(root, cc=missing, rustc=missing)
            self.assertEqual(report["status"], "fail")
            self.assertEqual(report["tools"]["c"]["status"], "compiler-unavailable")
            self.assertEqual(report["observations"]["clean"][DIRECTED]["rust"]["status"], "compiler-unavailable")
            self.assertTrue((root / CHECK_OUTPUT).is_file())
            with self.assertRaisesRegex(ValueError, "no retained compiler identity"):
                replay(root)

    @unittest.skipUnless(shutil.which("cc") and shutil.which("rustc"), "requires native C and Rust compilers")
    def test_native_check_controls_and_exact_replay(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            report = check(root, saved=wide_case())
            self.assertEqual(report["status"], "pass", report["verdicts"])
            directed = report["observations"]["clean"][DIRECTED]
            for language, run in directed.items():
                with self.subTest(language=language):
                    self.assertEqual(run["rows"][0]["scalar"], "0000000008074433")
                    self.assertEqual(run["rows"][0]["bytes"], "000102112233440708090a0b0c0d0e0f")
                    self.assertEqual(run["rows"][0]["bytes"], run["rows"][2]["bytes"])
                    self.assertEqual(run, report["observations"]["restored"][language])
                    build = report["builds"][f"{DIRECTED}/{language}-clean"]
                    self.assertEqual({"kernel", "harness", "object", "binary"}, build["artifacts"].keys())
                    self.assertEqual(len(build["commands"]), 2)
            self.assertEqual(encode(replay(root)), encode(report))

            retained = report["builds"][f"{DIRECTED}/rust-clean"]["artifacts"]
            for role in ("kernel", "binary"):
                path = root / retained[role]["path"]
                original = path.read_bytes()
                path.write_bytes(original + b"changed")
                with self.assertRaisesRegex(ValueError, "artifact hash mismatch"):
                    replay(root)
                path.write_bytes(original)

            report_path = root / CHECK_OUTPUT
            changed = deepcopy(report)
            inputs = changed["cases"][-1]["case"]["inputs"]
            inputs[0], inputs[1] = inputs[1], inputs[0]
            report_path.write_bytes(encode(changed))
            with self.assertRaisesRegex(ValueError, "saved case, geometry or oracle mismatch"):
                replay(root)
            changed = deepcopy(report)
            changed["observations"]["controls"]["stale"]["rows"][0]["scalar"] = "0000000008074433"
            report_path.write_bytes(encode(changed))
            with self.assertRaisesRegex(ValueError, "replay observations differ"):
                replay(root)
            report_path.write_bytes(encode(report))
            self.assertEqual(encode(replay(root)), encode(report))

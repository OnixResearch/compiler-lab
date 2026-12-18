import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class LeanMinimizeTest(unittest.TestCase):
    def test_fixture_reduces_and_replays(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    out,
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertEqual(
                process.returncode, 0, process.stdout + process.stderr
            )
            report = json.loads((Path(out) / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            self.assertTrue(report["marker_present"])
            self.assertEqual(report["original_guard"]["exit"], 0)
            self.assertEqual(report["minimize"]["exit"], 0)
            self.assertEqual(report["reduced_guard"]["exit"], 0)
            self.assertLess(report["reduced_bytes"], report["original_bytes"])
            self.assertIn("#guard_msgs", (Path(out) / "reduced.lean").read_text())
            self.assertGreater(
                (Path(out) / "minimize.stderr").stat().st_size, 0
            )
            self.assertEqual(report["proof_scope"], "proof_preserving")
            self.assertFalse(report["sorry_introduced"])
            self.assertIn("Tactic `rfl` failed", report["expected_message"])
            for name in ["lakefile.toml", "lean-toolchain", "lake-manifest.json"]:
                self.assertTrue((Path(out) / "config" / name).is_file())
            self.assertIn("Fixture.lean", report["project_sources"])
            self.assertIn("import Lean", report["original_imports"])
            self.assertEqual(report["reduced_imports"], [])

    def test_allow_sorry_marks_diagnostic_only(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    out,
                    "--allow-sorry",
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertEqual(
                process.returncode, 0, process.stdout + process.stderr
            )
            report = json.loads((Path(out) / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            self.assertEqual(report["proof_scope"], "diagnostic_only")
            self.assertTrue(report["sorry_introduced"])
            self.assertIn("sorry", (Path(out) / "reduced.lean").read_text())

    def test_each_pass_is_checked(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    out,
                    "--check-each-pass",
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertEqual(
                process.returncode, 0, process.stdout + process.stderr
            )
            report = json.loads((Path(out) / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            self.assertTrue(report["check_each_pass"])
            self.assertTrue(report["pass_checks"])
            for check in report["pass_checks"]:
                self.assertEqual(check["guard_exit"], 0, check)
            self.assertLess(report["reduced_bytes"], report["original_bytes"])

    def test_each_candidate_is_checked(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    out,
                    "--check-each-candidate",
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertEqual(
                process.returncode, 0, process.stdout + process.stderr
            )
            report = json.loads((Path(out) / "report.json").read_text())
            self.assertEqual(report["outcome"], "pass")
            self.assertTrue(report["check_each_candidate"])
            self.assertTrue(report["candidate_checks"])
            for check in report["candidate_checks"]:
                self.assertEqual(check["guard_exit"], 0, check)
            self.assertLess(report["reduced_bytes"], report["original_bytes"])

    def test_storage_budget_is_enforced(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            fixture = (
                root / "validation/lean_minimize/fixture/Fixture.lean"
            ).read_text()
            fake = Path(out) / "fake-minimize"
            fake.write_text(
                "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n"
                "  prev=\"$arg\"\ndone\n"
                "cat > \"$out\" <<'LEAN'\n"
                + fixture
                + "LEAN\ndd if=/dev/zero of=\"${out%/*}/large.bin\" bs=1048576 count=2 2>/dev/null\nexit 0\n"
            )
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                    "--max-storage-mib",
                    "1",
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertTrue(report["storage_exceeded"])
            self.assertEqual(report["reduced_guard"]["exit"], 0)

    def test_minimizer_timeout_is_not_accepted(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            fake = Path(out) / "slow-minimize"
            fake.write_text("#!/bin/sh\nsleep 10\nexit 0\n")
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                    "--timeout-ms",
                    "5000",
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertTrue(report["minimize"]["timeout"])
            self.assertIsNone(report["minimize"]["exit"])

    def test_failed_final_replay_is_not_accepted(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            fake = Path(out) / "fake-minimize"
            fake.write_text(
                "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n"
                "  prev=\"$arg\"\ndone\n"
                "printf 'this is not Lean\\n' > \"$out\"\nexit 0\n"
            )
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertFalse(report["marker_present"])
            self.assertNotEqual(report["reduced_guard"]["exit"], 0)

    def test_injected_sorry_is_not_proof_preserving(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            reduced = (
                root / "validation/lean_minimize/fixture/Fixture.lean"
            ).read_text().replace("theorem helper : 1 = 1 := by rfl", "theorem helper : 1 = 1 := by sorry")
            fake = Path(out) / "fake-minimize"
            fake.write_text(
                "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n"
                "  prev=\"$arg\"\ndone\n"
                "cat > \"$out\" <<'LEAN'\n"
                + reduced
                + "LEAN\nexit 0\n"
            )
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertEqual(report["proof_scope"], "proof_preserving")
            self.assertTrue(report["sorry_introduced"])
            self.assertEqual(report["reduced_guard"]["exit"], 0)

    def test_unrelated_failure_is_not_accepted(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            fake = Path(out) / "fake-minimize"
            fake.write_text(
                "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n"
                "  prev=\"$arg\"\ndone\n"
                "cat > \"$out\" <<'LEAN'\n"
                "/--\nerror: different diagnostic\n-/\n"
                "#guard_msgs in\nexample : 1 = 2 := by rfl\n"
                "LEAN\nexit 0\n"
            )
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertTrue(report["marker_present"])
            self.assertNotEqual(report["reduced_guard"]["exit"], 0)

    def test_missing_import_is_not_accepted(self):
        import os
        import stat

        root = Path(__file__).resolve().parents[1]
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean toolchain is not built")

        with tempfile.TemporaryDirectory() as out:
            fake = Path(out) / "fake-minimize"
            fake.write_text(
                "#!/bin/sh\nout=''\nprev=''\nfor arg in \"$@\"; do\n"
                "  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n"
                "  prev=\"$arg\"\ndone\n"
                "cat > \"$out\" <<'LEAN'\n"
                "import Missing.Module\n"
                "/--\nerror: Tactic `rfl` failed\n-/\n"
                "#guard_msgs in\nexample : 1 + 1 = 3 := by rfl\n"
                "LEAN\nexit 0\n"
            )
            fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
            assert os.access(fake, os.X_OK)
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--minimizer",
                    str(fake),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertTrue(report["marker_present"])
            self.assertNotEqual(report["reduced_guard"]["exit"], 0)

    def test_substituted_toolchain_is_not_accepted(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        alternate = (
            root
            / ".tools/lean-repl/elan/toolchains/leanprover--lean4---v4.33.0"
        )
        if (
            not minimizer.is_file()
            or not (toolchain / "bin/lean").is_file()
            or not (alternate / "bin/lean").is_file()
        ):
            self.skipTest("The pinned Lean toolchains are not built")

        with tempfile.TemporaryDirectory() as out:
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--lean-toolchain",
                    str(alternate),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertFalse(report["toolchain_matches"])

    def test_changed_expected_message_is_not_accepted(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            source = Path(out) / "Changed.lean"
            fixture = (
                root / "validation/lean_minimize/fixture/Fixture.lean"
            ).read_text()
            source.write_text(
                fixture.replace(
                    "error: Tactic `rfl` failed",
                    "error: changed expected message",
                    1,
                )
            )
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--source",
                    str(source),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertNotEqual(report["original_guard"]["exit"], 0)

    def test_erased_guard_is_not_accepted(self):
        root = Path(__file__).resolve().parents[1]
        minimizer = root / ".tools/lean-minimizer/.lake/build/bin/minimize"
        toolchain = root / ".tools/lean4331/lean-4.33.1-darwin_aarch64"
        if not minimizer.is_file() or not (toolchain / "bin/lean").is_file():
            self.skipTest("The pinned Lean minimizer is not built")

        with tempfile.TemporaryDirectory() as out:
            source = Path(out) / "Broken.lean"
            source.write_text(
                (root / "validation/lean_minimize/fixture/Fixture.lean")
                .read_text()
                .replace("#guard_msgs in\n", "")
            )
            report_path = Path(out) / "out/report.json"
            process = subprocess.run(
                [
                    sys.executable,
                    str(root / "validation/lean_minimize/run.py"),
                    "--out",
                    str(Path(out) / "out"),
                    "--source",
                    str(source),
                ],
                cwd=root,
                capture_output=True,
                text=True,
                timeout=300,
            )
            self.assertNotEqual(process.returncode, 0)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["outcome"], "fail")
            self.assertFalse(report["marker_present"])
            self.assertNotEqual(report["original_guard"]["exit"], 0)


if __name__ == "__main__":
    unittest.main()

"""Unit tests for the lane tool inventory and version probes."""

import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent.parent / "nix/setup-lane-tools.py"


def load():
    spec = importlib.util.spec_from_file_location("setup_lane_tools", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class VersionLineTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()

    def test_a_banner_row_does_not_win_over_the_version(self):
        text = "----\nVersion: 2.5\nWord size: 64 bits\n"
        self.assertEqual(self.tools.version_line(text, Path("tool")), "Version: 2.5")

    def test_souffle_keeps_its_empty_version_label(self):
        text = "----\nVersion: \nWord size: 64 bits\n"
        self.assertEqual(self.tools.version_line(text, Path("souffle")), "Version:")

    def test_a_digit_line_wins_before_a_plain_line(self):
        text = "Usage: tool\nbuild 7\n"
        self.assertEqual(self.tools.version_line(text, Path("tool")), "build 7")

    def test_a_long_probe_path_does_not_truncate_the_banner(self):
        path = Path("/checkout", "long-directory-" * 16, "bin/install_name_tool")
        text = f"Usage: {path} [-id name] input"
        self.assertEqual(self.tools.version_line(text, path), "Usage: install_name_tool [-id name] input")


class DeclaredBinariesTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()

    def test_only_darwin_requires_the_apple_link_tool(self):
        self.assertNotIn("cctools", self.tools.tools_for("x86_64-linux"))
        self.assertEqual(self.tools.tools_for("aarch64-darwin")["cctools"], ["install_name_tool"])


class RunnerPathTest(unittest.TestCase):
    def test_only_recorded_bin_directories_supply_commands(self):
        tools = load()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tools.STATE = root
            for name in ("archived", "current", "second"):
                bin_dir = root / name / "bin"
                bin_dir.mkdir(parents=True)
                (bin_dir / "python3").symlink_to(sys.executable)
            (root / "data").mkdir()
            records = {name: {"out_link": str(root / name)} for name in ("second", "data", "current")}
            path = tools.runner_path(records, ["python3"])
            self.assertEqual(shutil.which("python3", path=path), str(root / "current/bin/python3"))
            self.assertNotIn(str(root / "archived/bin"), path.split(os.pathsep))
            self.assertNotIn(str(root / "data/bin"), path.split(os.pathsep))

    def test_system_utilities_cannot_satisfy_a_required_pin(self):
        with self.assertRaisesRegex(SystemExit, "sh is absent from the recorded"):
            load().runner_path({}, ["sh"])


class ManifestInventoryTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tools.STATE = Path(directory.name)
        self.tools.MANIFEST = self.tools.STATE / "manifest.json"

    def save(self, records):
        self.tools.MANIFEST.write_text(json.dumps({"schema": 1, "tools": records}))

    def test_verify_rejects_a_missing_tool(self):
        self.save({})
        with self.assertRaisesRegex(SystemExit, "missing tools: .*zarith"):
            self.tools.verify({"zarith": []}, {"zarith": "out"})

    def test_verify_rejects_an_extra_data_only_tool(self):
        records = {}
        for name in ("zarith", "retired"):
            path = self.tools.STATE / name
            path.mkdir()
            records[name] = {"out_link": str(path.resolve()), "binaries": {}}
        self.save(records)
        with self.assertRaisesRegex(SystemExit, "unexpected tools: .*retired"):
            self.tools.verify({"zarith": []}, {"zarith": "out"})

    def test_verify_reports_drift_at_the_named_dev_output(self):
        live = self.tools.STATE / "replacement"
        live.mkdir()
        (self.tools.STATE / "llvm-dev-dev").symlink_to(live, target_is_directory=True)
        self.save({"llvm-dev": {"out_link": "/old-output", "binaries": {}}})
        with self.assertRaises(SystemExit) as failure:
            self.tools.verify({"llvm-dev": []}, {"llvm-dev": "dev"})
        self.assertIn(f"live path is {live.resolve()}", str(failure.exception))


class VersionIdentityTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()

    def test_a_version_with_a_digit_stays_alone(self):
        self.assertEqual(
            self.tools.version_identity("rustc 1.99.0 (b940084d7)", "store-rust"),
            "rustc 1.99.0 (b940084d7)",
        )

    def test_a_probe_without_a_digit_records_the_store_name(self):
        self.assertEqual(
            self.tools.version_identity("Version:", "hash-souffle-2.5"),
            "Version: (store hash-souffle-2.5)",
        )


if __name__ == "__main__":
    unittest.main()

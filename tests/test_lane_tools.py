"""Unit tests for the lane tool version probes."""

import importlib.util
from pathlib import Path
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
        self.assertEqual(self.tools.version_line(text), "Version: 2.5")

    def test_souffle_keeps_its_empty_version_label(self):
        text = "----\nVersion: \nWord size: 64 bits\n"
        self.assertEqual(self.tools.version_line(text, "souffle"), "Version:")

    def test_a_digit_line_wins_before_a_plain_line(self):
        text = "Usage: tool\nbuild 7\n"
        self.assertEqual(self.tools.version_line(text), "build 7")


class DeclaredBinariesTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()

    def test_two_tools_are_data_only(self):
        declared = self.tools.TOOLS
        self.assertEqual(len(declared), 27)
        data_only = sorted(name for name, binaries in declared.items() if not binaries)
        # Zarith and the Rocq standard library carry data, not executables.
        self.assertEqual(data_only, ["rocq-stdlib", "zarith"])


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

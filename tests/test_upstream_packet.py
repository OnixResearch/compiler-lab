"""Check the local upstream packet contract without a compiler or network."""

from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
DOC = ROOT / "docs" / "upstream-defects.md"
MAIN = ROOT / "examples" / "upstream_packet" / "main.rs"
RUST = ROOT / "examples" / "upstream_packet" / "rust.rs"
C_FAMILY = ROOT / "examples" / "upstream_packet" / "c_family.rs"


class PacketContract(unittest.TestCase):
    def test_each_format_has_one_documented_predicate(self):
        text = DOC.read_text(encoding="utf-8")
        for row in ("| `c-family` |", "| `rust` |", "| `clif` |"):
            self.assertIn(row, text)
        self.assertIn("verified O0 result", text)
        self.assertIn("internal compiler error with exit 101", text)
        self.assertIn("standalone runner", text)
        self.assertIn("`unsupported`", text)

    def test_docs_name_the_trust_flag_control_and_local_review(self):
        text = DOC.read_text(encoding="utf-8")
        for value in ("--trust-rust-source", "reproduced_control", "`inspect`", "`approve`", "`share`"):
            self.assertIn(value, text)
        self.assertIn("No command uploads the packet", text)
        self.assertIn("No command creates an upstream issue", text)

    def test_the_cli_has_only_local_actions(self):
        source = MAIN.read_text(encoding="utf-8")
        block = re.search(r"enum Action \{(.*?)\n\}", source, re.S).group(1)
        variants = re.findall(r"^    ([A-Z]\w+)", block, re.M)
        self.assertEqual(variants, ["Verify", "Inspect", "Approve", "Share", "CompilerExplorer"])

    def test_the_exporter_has_no_network_or_upload_path(self):
        source = MAIN.read_text(encoding="utf-8")
        for forbidden in ("std::net", "TcpStream", "reqwest", "ureq", "curl", "wget",
                          "api.github.com", 'Command::new("gh")'):
            self.assertNotIn(forbidden, source)
        self.assertEqual(source.count("https://"), 1)
        self.assertIn("https://godbolt.org/clientstate/", source)

    def test_clif_is_refused_without_a_standalone_runner(self):
        source = MAIN.read_text(encoding="utf-8")
        self.assertRegex(source, r"Format::Clif => Err\(unsupported\(")
        self.assertIn("standalone driver", source)

    def test_the_admitted_paths_are_present(self):
        self.assertTrue(C_FAMILY.is_file())
        self.assertTrue(RUST.is_file())
        self.assertIn("shareable_blake3", MAIN.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()

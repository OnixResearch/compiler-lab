"""Unit tests for the Veil re-pin and dependency verification."""

import importlib.util
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent.parent / "nix/setup-veil.py"


def load():
    spec = importlib.util.spec_from_file_location("setup_veil", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def manifest(url, revision):
    return {
        "version": "1.3.0",
        "packages": [
            {"name": "batteries", "url": "https://github.com/leanprover-community/batteries", "rev": "abc"},
            {"name": "Lasso", "url": url, "rev": revision},
        ],
    }


class PinIdentityTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()
        # The git revision read is the only external call in verify_pins.
        self.tools.checked = lambda args, cwd, env: (self.tools.VEIL + "\n", 0, 0)

    def tree(self, packages):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        (root / self.tools.TOOLCHAIN).write_text(self.tools.LEAN + "\n")
        (root / self.tools.MANIFEST).write_text(json.dumps(packages))
        return root

    def test_the_issue_276_pins_are_unchanged(self):
        self.assertEqual(
            self.tools.VEIL,
            "578ec0b77a0936cb502e15bdb468047211abd6b9",
        )
        self.assertEqual(
            self.tools.LASSO,
            "74515461312c16e466a0fbd1f0debc1acae564ad",
        )
        self.assertEqual(self.tools.LEAN, "leanprover/lean4:v4.35.0")

    def test_the_exact_lasso_pin_is_accepted(self):
        head, lean, packages = self.tools.verify_pins(
            self.tree(manifest(self.tools.LASSO_URL + ".git", self.tools.LASSO)), None
        )
        self.assertEqual(head, self.tools.VEIL)
        self.assertEqual(lean, self.tools.LEAN)
        self.assertEqual(packages["Lasso"]["rev"], self.tools.LASSO)

    def test_a_missing_lasso_package_fails_closed(self):
        with self.assertRaisesRegex(self.tools.Stop, "does not consume Lasso"):
            self.tools.verify_pins(self.tree({"packages": []}), None)

    def test_a_changed_lasso_url_fails_closed(self):
        root = self.tree(manifest("https://github.com/other/Lasso", self.tools.LASSO))
        with self.assertRaisesRegex(self.tools.Stop, "Lasso URL drift"):
            self.tools.verify_pins(root, None)

    def test_a_changed_lasso_revision_fails_closed(self):
        root = self.tree(manifest(self.tools.LASSO_URL, "0" * 40))
        with self.assertRaisesRegex(self.tools.Stop, "Lasso revision drift"):
            self.tools.verify_pins(root, None)

    def test_a_manifest_without_packages_fails_closed(self):
        root = self.tree({"version": "1.3.0"})
        with self.assertRaisesRegex(self.tools.Stop, "no package list"):
            self.tools.verify_pins(root, None)

    def test_a_lean_drift_fails_closed(self):
        root = self.tree(manifest(self.tools.LASSO_URL, self.tools.LASSO))
        (root / self.tools.TOOLCHAIN).write_text("leanprover/lean4:v4.36.0\n")
        with self.assertRaisesRegex(self.tools.Stop, "Lean toolchain drift"):
            self.tools.verify_pins(root, None)

    def test_darwin_usage_reports_bytes(self):
        if sys.platform != "darwin":
            self.skipTest("The byte conversion applies to Darwin only.")
        self.assertEqual(self.tools.rss_kib(2 * 1024), 2)


class PanicPositionTest(unittest.TestCase):
    def setUp(self):
        self.tools = load()

    def test_a_panic_after_the_verdict_is_recorded(self):
        output = "✅ No violation (explored 3 states)\nPANIC at EmitUtil:42:8\n"
        self.assertTrue(self.tools.panic_after_verdict(output))

    def test_a_panic_before_the_verdict_is_not_after_it(self):
        output = "PANIC at EmitUtil:42:8\n✅ No violation (explored 3 states)\n"
        self.assertFalse(self.tools.panic_after_verdict(output))

    def test_a_failure_verdict_still_checks_the_tail(self):
        output = "❌ Violation: safety_failure\nPANIC at EmitUtil:42:8\n"
        self.assertTrue(self.tools.panic_after_verdict(output))

    def test_a_clean_verdict_has_no_panic(self):
        output = "✅ No liveness violation (checked 1 properties)\n"
        self.assertFalse(self.tools.panic_after_verdict(output))


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Test inventory reconciliation without external validation tools."""

import json
import runpy
import subprocess
import tempfile
import unittest
from pathlib import Path


inventory = runpy.run_path(Path(__file__).with_name("validation-inventory.py"))
ROOT = inventory["ROOT"]
HELP = """\
Run selected checks for several Rust backends.

Usage: compiler-lab validate <COMMAND>

Commands:
  mir           Capture or compare versioned MIR snapshots
  help          Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help

Checks not compiled in this binary:
  repair: build with --features validation-verus
  statement-audit: build with --features validation-verus
"""


def capabilities(profiles=("mir",), disabled=None, wasm=None, modes=None):
    return {
        "profiles": [{"id": profile} for profile in profiles],
        "disabled_profiles": disabled or [],
        "backends": [
            {"id": "clif", "modes": ["execute"],
             "operations": [{"operation": "replay_execution", "state": "supported"}]},
            {"id": "wasm", "modes": modes or ["execute", "wasm-cranelift", "wasm-winch"],
             "operations": [{"operation": "replay_execution", "state": "supported"}]},
        ],
        **({"disabled_wasm_mode": wasm} if wasm else {}),
    }


def disabled_profile(name, feature):
    return {"id": name, "required_feature": feature}


def fake_binary(directory, name, body):
    path = Path(directory) / name
    path.write_text("#!/bin/sh\n" + body)
    path.chmod(0o755)
    return path


class InventoryTest(unittest.TestCase):
    def setUp(self):
        self.handlers = inventory["source_handlers"](ROOT)
        self.disabled = {
            name: row["required_feature"] for name, row in self.handlers.items()
            if row["required_feature"]
        }
        self.active = set(self.handlers) - set(self.disabled)

    def test_core_reconciles_tracked_paths_and_blocked_evidence(self):
        report = inventory["reconcile"](ROOT, self.active, self.disabled)
        rows = {row["directory"]: row for row in report["directories"]}
        tracked = subprocess.check_output(
            ["git", "ls-files", "-z", "--", "validation/"], cwd=ROOT
        ).decode().split("\0")
        self.assertEqual(set(rows), {str(Path(*path.split("/")[:2]))
                                     for path in tracked if path.count("/") >= 2})
        self.assertEqual(len(rows), len(report["directories"]))
        blocked = rows["validation/cuda_frontends"]
        self.assertEqual(blocked["classification"], "blocked-evidence")
        self.assertEqual(blocked["scope"], "optional")
        self.assertEqual(blocked["commands"], [])
        self.assertIn("validation/cuda_frontends", report["unmatched_directories"])
        adapter = rows["validation/adapter_conformance"]
        self.assertIn("validate adapter-conformance", {row["command"] for row in adapter["commands"]})
        self.assertEqual(adapter["scope"], "core")
        joined = {row["command"] for entry in rows.values() for row in entry["commands"]}
        unmatched = {row["command"] for row in report["unmatched_commands"]}
        self.assertFalse(joined & unmatched)
        self.assertEqual(joined | unmatched, {f"validate {name}" for name in self.handlers})

    def test_invented_and_missing_commands_are_rejected(self):
        for active in (self.active | {"cuda-frontends"}, self.active - {"mir"}):
            with self.subTest(active=active), self.assertRaises(ValueError):
                inventory["reconcile"](ROOT, active, self.disabled)

    def test_wrong_feature_is_rejected(self):
        with self.assertRaises(ValueError):
            inventory["reconcile"](ROOT, self.active, dict(self.disabled, repair="spacewasm"))


class ProfileTest(unittest.TestCase):
    def test_help_and_compiled_and_disabled_profiles(self):
        disabled = {"repair": "validation-verus", "statement-audit": "validation-verus"}
        matrix = capabilities(disabled=[disabled_profile(name, feature)
                                        for name, feature in disabled.items()])
        self.assertEqual(inventory["profile_inventory"](HELP, matrix),
                         ({"mir"}, disabled))

    def test_help_disagrees_with_capabilities(self):
        disabled = {"repair": "validation-verus", "statement-audit": "validation-verus"}
        matrix = capabilities(disabled=[disabled_profile(name, feature)
                                        for name, feature in disabled.items()])
        for text, changed in (
            (HELP.replace("  mir           Capture or compare versioned MIR snapshots\n", ""), matrix),
            (HELP, capabilities(profiles=("mir", "conformance"),
                                disabled=matrix["disabled_profiles"])),
            (HELP.replace("  repair: build with --features validation-verus\n", ""), matrix),
            (HELP, capabilities(profiles=("mir", "repair"),
                                disabled=[disabled_profile("statement-audit", "validation-verus")])),
        ):
            with self.subTest(text=text[-80:]), self.assertRaises(ValueError):
                inventory["profile_inventory"](text, changed)

    def test_disabled_command_reports_the_feature(self):
        with tempfile.TemporaryDirectory() as directory:
            accepted = fake_binary(directory, "accepted", (
                'if [ "$1" = validate ] && [ "$2" = repair ]; then\n'
                '  echo "error: validate repair is not compiled. Build with --features validation-verus." >&2\n'
                "  exit 2\nfi\nexit 1\n"))
            refused = fake_binary(directory, "refused", 'echo "error: validate repair is not compiled." >&2\n')
            rows = inventory["disabled_commands"](accepted, {"repair": "validation-verus"})
            self.assertEqual([row["exit"] for row in rows], [2])
            for binary in (refused, fake_binary(directory, "silent", "exit 0\n")):
                with self.subTest(binary=binary.name), self.assertRaises(ValueError):
                    inventory["disabled_commands"](binary, {"repair": "validation-verus"})

    def test_replay_expectations_follow_the_wasm_feature(self):
        wasm = disabled_profile("wasm-spacewasm", "spacewasm")
        report = inventory["replay_expectations"](capabilities(wasm=wasm))
        lanes = {row["lane"]: row for row in report["lanes"]}
        self.assertEqual(lanes["clif"]["replay"], "supported")
        self.assertEqual(lanes["wasm"]["unavailable_modes"],
                         [{"mode": "wasm-spacewasm", "required_feature": "spacewasm"}])
        self.assertNotIn("wasm-spacewasm", lanes["wasm"]["modes"])
        self.assertEqual(report["bundle_schema"], 1)
        compiled = inventory["replay_expectations"](
            capabilities(modes=["execute", "wasm-cranelift", "wasm-spacewasm"]))
        self.assertEqual(compiled["lanes"][1]["unavailable_modes"], [])
        json.dumps(report)
        for matrix in (capabilities(wasm=wasm, modes=["execute", "wasm-spacewasm"]),
                       capabilities(modes=["execute", "wasm-cranelift"])):
            with self.subTest(matrix=matrix), self.assertRaises(ValueError):
                inventory["replay_expectations"](matrix)


if __name__ == "__main__":
    unittest.main()

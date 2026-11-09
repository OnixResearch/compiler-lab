"""Check capability selection distinguishes support, host, and evidence."""

from copy import deepcopy
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SPEC = importlib.util.spec_from_file_location(
    "capabilities", Path(__file__).resolve().parents[1] / "examples/capabilities.py"
)
capabilities = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(capabilities)


def tool(identity="cc", state="present"):
    return {
        "id": identity, "program": identity, "purpose": "Compile generated C.",
        "shared": False,
        "host": {"state": state, "detail": "Found at /usr/bin/cc", "exercised": False},
    }


def backend(identity, tools, reduction="supported"):
    states = {"campaign_execution": "supported", "replay_execution": "supported",
              "reduction": reduction, "benchmark": "supported"}
    return {
        "id": identity, "lane": identity, "tools": tools,
        "case_features": ["scalar"], "contract": "accepted_ignored",
        "modes": [f"{identity}-O0"],
        "reference_backends": [] if reduction == "unsupported" else ["reference"],
        "benchmark_families": [],
        "operations": [{
            "operation": operation, "state": state,
            "reason": ("No verified reference backend exists for this lane."
                       if state == "unsupported"
                       else "The capability table declares this decision."),
        } for operation, state in states.items()],
        "evidence": {"state": "unverified", "detail": "No run happened."},
    }


def matrix():
    return {
        "schema": 1, "lab_version": "0.1.0", "scope": "Declared from dispatch code.",
        "tool_dependencies": [tool()],
        "selectors": [],
        "backends": [
            backend("alpha", [], reduction="unsupported"),
            backend("beta", ["cc"]),
        ],
        "benchmark_families": [],
        "profiles": [{
            "id": "wasm-proof", "purpose": "Check exact Wasm bytes.",
            "tools": ["cc"], "prerequisites": ["A pinned closure."],
            "unsupported_case_features": ["buffers"], "restrictions": [],
            "evidence": {"state": "unverified", "detail": "No run happened."},
        }],
    }


class CapabilityContractTests(unittest.TestCase):
    def test_execution_support_does_not_imply_reduction_or_proof_support(self):
        index = capabilities.matrix(matrix())
        execution = capabilities.select_backend(index, "alpha", "campaign_execution")
        reduction = capabilities.select_backend(index, "alpha", "reduction")
        self.assertEqual(execution["state"], "available")
        self.assertEqual(reduction["state"], "unsupported")
        self.assertIn("No verified reference backend", reduction["reason"])
        profile = capabilities.select_profile(index, "wasm-proof")
        self.assertEqual(profile["state"], "available")
        self.assertTrue(profile["evidence"])
        self.assertNotIn("verified", profile["evidence"].lower())

    def test_an_absent_tool_reports_unavailable(self):
        report = matrix()
        report["tool_dependencies"][0]["host"] = {
            "state": "absent", "detail": "No executable named cc exists on PATH",
            "exercised": False,
        }
        index = capabilities.matrix(report)
        plan = capabilities.select_backend(index, "beta", "campaign_execution")
        self.assertEqual(plan["state"], "unavailable")
        self.assertIn("cc is absent", plan["reason"])
        self.assertIn("compiled support exists", plan["reason"])

    def test_choose_reports_every_rejected_candidate(self):
        index = capabilities.matrix(matrix())
        plan = capabilities.choose(index, "reduction", prefer=["alpha"])
        self.assertEqual(plan["chosen"]["subject"], "beta")
        self.assertEqual([item["subject"] for item in plan["rejected"]], ["alpha"])

    def test_an_unknown_operation_or_backend_fails(self):
        index = capabilities.matrix(matrix())
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.select_backend(index, "alpha", "proof")
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.select_backend(index, "gamma", "campaign_execution")
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.choose(index, "proof")

    def test_a_matrix_that_claims_a_tool_run_is_rejected(self):
        report = matrix()
        report["tool_dependencies"][0]["host"]["exercised"] = True
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.matrix(report)

    def test_a_matrix_that_claims_verified_evidence_is_rejected(self):
        report = matrix()
        report["backends"][0]["evidence"]["state"] = "verified"
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.matrix(report)
        report = matrix()
        report["profiles"][0]["evidence"]["state"] = "verified"
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.matrix(report)

    def test_unsupported_versions_and_duplicate_identities_are_rejected(self):
        report = matrix()
        for version in [None, True, 2]:
            report["schema"] = version
            with self.subTest(version=version), self.assertRaises(capabilities.CapabilityError):
                capabilities.matrix(report)
        report = matrix()
        report["backends"].append(deepcopy(report["backends"][0]))
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.matrix(report)

    def test_an_undeclared_tool_is_rejected(self):
        report = matrix()
        report["backends"][0]["tools"] = ["ghost"]
        with self.assertRaises(capabilities.CapabilityError):
            capabilities.matrix(report)

    def test_the_published_command_output_satisfies_the_contract(self):
        binary = Path(__file__).resolve().parents[1] / "target/debug/compiler-lab"
        if not binary.exists():
            self.skipTest("Build the compiler-lab binary first")
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory) / "capabilities"
            result = subprocess.run([binary, "capabilities", "--out", out],
                                    capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 0, result.stderr)
            published = json.loads(result.stdout)
            self.assertEqual(json.loads((out / "capabilities.json").read_text()), published)
            index = capabilities.matrix(published)
            plan = capabilities.select_backend(index, "zig", "reduction")
            self.assertEqual(plan["state"], "unsupported")
            counts = capabilities.summarize(index, "campaign_execution")
            self.assertGreater(counts["available"] + counts["unavailable"], 0)


if __name__ == "__main__":
    unittest.main()

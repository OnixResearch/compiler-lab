"""Check hardware contracts separate inspection, admission, and a checker run."""

from copy import deepcopy
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("hardware", ROOT / "examples/hardware.py")
hardware = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(hardware)

FIXTURES = ROOT / "src/validation/hardware/fixtures"


def fixture(name):
    return hardware.load(FIXTURES / name)


class HardwareContractTests(unittest.TestCase):
    def test_the_binding_excludes_provenance_and_tracks_frozen_fields(self):
        manifest = fixture("combinational.manifest.json")
        changed = deepcopy(manifest)
        changed["provenance"]["candidate_id"] = "another-generator"
        self.assertEqual(hardware.binding(manifest), hardware.binding(changed))
        changed["contract"]["reference"]["identity"] = "sha256:other"
        self.assertNotEqual(hardware.binding(manifest), hardware.binding(changed))

    def test_the_binding_tracks_the_complete_assertion_collection(self):
        manifest = fixture("hosted.manifest.json")
        original = hardware.binding(manifest)
        cases = {}
        statement = deepcopy(manifest)
        statement["required_assertions"][0]["statement"] = "signed x >> rhs"
        cases["statement"] = statement
        location = deepcopy(manifest)
        location["required_assertions"][0]["location"] = "spec/tb.v:13"
        cases["location"] = location
        removed = deepcopy(manifest)
        removed["required_assertions"] = removed["required_assertions"][:1]
        cases["removal"] = removed
        added = deepcopy(manifest)
        added["required_assertions"].append(
            {"id": "exact-result", "location": "spec/tb.v:60",
             "statement": "the result is exact"})
        cases["addition"] = added
        substituted = deepcopy(manifest)
        substituted["required_assertions"][0]["id"] = "unsigned-shr"
        cases["identity"] = substituted
        for name, changed in cases.items():
            self.assertNotEqual(original, hardware.binding(changed), name)
        reordered = deepcopy(manifest)
        reordered["required_assertions"].reverse()
        self.assertEqual(original, hardware.binding(reordered))

    def test_a_malformed_required_assertion_refuses_the_binding(self):
        manifest = fixture("combinational.manifest.json")
        duplicated = deepcopy(manifest)
        duplicated["required_assertions"].append(
            deepcopy(duplicated["required_assertions"][0]))
        with self.assertRaises(hardware.HardwareError):
            hardware.binding(duplicated)
        with self.assertRaises(hardware.HardwareError):
            hardware.decide(duplicated, fixture("combinational.receipt.json"))
        for name in ("id", "location", "statement"):
            blank = deepcopy(manifest)
            blank["required_assertions"][0][name] = ""
            with self.assertRaises(hardware.HardwareError):
                hardware.binding(blank)
            absent = deepcopy(manifest)
            del absent["required_assertions"][0][name]
            with self.assertRaises(hardware.HardwareError):
                hardware.binding(absent)

    def test_a_changed_statement_never_reuses_evidence(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        changed = deepcopy(manifest)
        changed["required_assertions"][0]["statement"] = "out[i,j] = 0 for every input"
        self.assertNotEqual(hardware.binding(manifest), hardware.binding(changed))
        plan = hardware.decide(changed, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("different frozen manifest" in reason
                            for reason in plan["reasons"]))

    def test_coverage_must_bind_the_required_statement(self):
        manifest = fixture("combinational.manifest.json")
        receipt = fixture("combinational.receipt.json")
        changed = deepcopy(receipt)
        changed["coverage"]["assertions"][0]["statement"] = "signed x >> rhs"
        plan = hardware.decide(manifest, changed)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("binds a different statement" in reason
                            for reason in plan["reasons"]))
        substituted = deepcopy(receipt)
        substituted["coverage"]["assertions"][0]["id"] = "unsigned-shr"
        plan = hardware.decide(manifest, substituted)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("is unmapped" in reason for reason in plan["reasons"]))
        blank = deepcopy(receipt)
        del blank["coverage"]["assertions"][0]["statement"]
        plan = hardware.decide(manifest, blank)
        self.assertEqual(plan["outcome"], "rejected")

    def test_an_earlier_binding_version_rejects(self):
        manifest = fixture("combinational.manifest.json")
        receipt = fixture("combinational.receipt.json")
        earlier = deepcopy(receipt)
        earlier["subject"]["binding_version"] = 1
        plan = hardware.decide(manifest, earlier)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("earlier frozen identity version" in reason
                            for reason in plan["reasons"]))
        absent = deepcopy(receipt)
        del absent["subject"]["binding_version"]
        self.assertEqual(hardware.decide(manifest, absent)["outcome"], "rejected")

    def test_the_expected_inventory_rejects_an_omitted_partition(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        pruned = deepcopy(receipt)
        for claim in pruned["evidence"]:
            claim["partitions"] = claim["partitions"][:1]
        plan = hardware.decide(manifest, pruned)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("lacks the expected partition row-1" in reason
                            for reason in plan["reasons"]))
        duplicated = deepcopy(receipt)
        duplicated["evidence"][0]["partitions"].append(
            deepcopy(duplicated["evidence"][0]["partitions"][0]))
        plan = hardware.decide(manifest, duplicated)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("repeats the partition row-0" in reason
                            for reason in plan["reasons"]))
        substituted = deepcopy(receipt)
        substituted["evidence"][0]["partitions"][1]["id"] = "row-9"
        plan = hardware.decide(manifest, substituted)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("lacks the expected partition row-1" in reason
                            for reason in plan["reasons"]))
        self.assertTrue(any("unexpected partition row-9" in reason
                            for reason in plan["reasons"]))
        unchecked = deepcopy(receipt)
        unchecked["evidence"][0]["partitions"][0]["status"] = "unchecked"
        self.assertEqual(hardware.decide(manifest, unchecked)["outcome"], "rejected")

    def test_a_completion_marker_cannot_hide_an_omitted_partition(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        receipt["evidence"][0]["partitions"].pop()
        receipt["coverage"]["completion"] = "provider-declared-complete"
        plan = hardware.decide(manifest, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("lacks the expected partition row-1" in reason
                            for reason in plan["reasons"]))

    def test_the_inventory_binds_admission(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        changed = deepcopy(manifest)
        changed["contract"]["acceptance"]["inventory"]["claims"][0]["partitions"][1] = "row-2"
        self.assertNotEqual(hardware.binding(manifest), hardware.binding(changed))
        plan = hardware.decide(changed, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("different frozen manifest" in reason
                            for reason in plan["reasons"]))
        strategy = deepcopy(manifest)
        strategy["contract"]["acceptance"]["inventory"]["strategy"] = "by-kernel"
        self.assertNotEqual(hardware.binding(manifest), hardware.binding(strategy))
        property_map = deepcopy(manifest)
        property_map["contract"]["acceptance"]["inventory"]["properties"][0][
            "imported_property"] = "prop_other"
        plan = hardware.decide(property_map, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("must import the property prop_other" in reason
                            for reason in plan["reasons"]))
        legacy = deepcopy(manifest)
        del legacy["contract"]["acceptance"]["inventory"]
        plan = hardware.decide(legacy, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("declares no expected inventory" in reason
                            for reason in plan["reasons"]))

    def test_an_alternative_partition_strategy_admits_its_own_evidence(self):
        manifest = fixture("combinational-strategy.manifest.json")
        receipt = fixture("combinational-strategy.receipt.json")
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        default_manifest = fixture("combinational.manifest.json")
        default_receipt = fixture("combinational.receipt.json")
        self.assertNotEqual(hardware.binding(manifest), hardware.binding(default_manifest))
        self.assertEqual(hardware.decide(manifest, default_receipt)["outcome"], "rejected")
        self.assertEqual(hardware.decide(default_manifest, receipt)["outcome"], "rejected")

    def test_a_malformed_inventory_refuses_validation(self):
        manifest = fixture("i32-tensor.manifest.json")
        duplicated = deepcopy(manifest)
        entry = duplicated["contract"]["acceptance"]["inventory"]["claims"][0]
        duplicated["contract"]["acceptance"]["inventory"]["claims"].append(deepcopy(entry))
        with self.assertRaises(hardware.HardwareError):
            hardware.manifest_problems(duplicated)
        with self.assertRaises(hardware.HardwareError):
            hardware.decide(duplicated, fixture("i32-tensor.receipt.json"))
        for name in ("strategy", "claims"):
            blank = deepcopy(manifest)
            if name == "strategy":
                blank["contract"]["acceptance"]["inventory"]["strategy"] = ""
            else:
                blank["contract"]["acceptance"]["inventory"]["claims"][0]["partitions"] = []
            with self.assertRaises(hardware.HardwareError):
                hardware.manifest_problems(blank)
        unknown = deepcopy(manifest)
        unknown["contract"]["acceptance"]["inventory"]["properties"][0]["assertion"] = "absent"
        with self.assertRaises(hardware.HardwareError):
            hardware.manifest_problems(unknown)

    def test_inspection_is_not_admission(self):
        manifest = fixture("combinational.manifest.json")
        plan = hardware.decide(manifest, None)
        self.assertEqual(plan["outcome"], "inspected")
        self.assertIn("not admission", plan["reasons"][0])

    def test_a_renamed_candidate_rejects(self):
        manifest = fixture("combinational.manifest.json")
        receipt = fixture("combinational.receipt.json")
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        renamed = deepcopy(receipt)
        renamed["subject"]["contract_id"] = "another-contract"
        plan = hardware.decide(manifest, renamed)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("different contract" in reason for reason in plan["reasons"]))

    def test_a_device_identity_is_never_attested(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        claimed = deepcopy(receipt)
        claimed["execution"]["device_observation"]["attested"] = True
        plan = hardware.decide(manifest, claimed)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("attested" in reason for reason in plan["reasons"]))

    def test_a_host_only_claim_cannot_satisfy_device_behaviour(self):
        manifest = fixture("i32-tensor.manifest.json")
        receipt = fixture("i32-tensor.receipt.json")
        receipt["execution"]["mode"] = "simulation"
        receipt["execution"]["device_observation"] = None
        plan = hardware.decide(manifest, receipt)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("device observation" in reason for reason in plan["reasons"]))

    def test_historical_and_stale_markers_reject(self):
        manifest = fixture("combinational.manifest.json")
        receipt = fixture("combinational.receipt.json")
        receipt["check"]["state"] = "historical"
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "rejected")
        receipt["check"]["state"] = "fresh"
        self.assertEqual(hardware.decide(manifest, receipt)["outcome"], "accepted")
        plan = hardware.decide(manifest, receipt, require_fresh=True)
        self.assertEqual(plan["outcome"], "accepted")
        receipt["check"]["state"] = "historical"
        self.assertEqual(hardware.decide(manifest, receipt, require_fresh=True)["outcome"],
                         "rejected")

    def test_bounded_depth_timeout_and_omission_reject(self):
        manifest = fixture("combinational.manifest.json")
        receipt = fixture("combinational.receipt.json")
        shallow = deepcopy(receipt)
        shallow["evidence"][1]["bounded_depth"] = 4
        self.assertEqual(hardware.decide(manifest, shallow)["outcome"], "rejected")
        timed = deepcopy(receipt)
        timed["evidence"][0]["partitions"][0]["status"] = "timeout"
        self.assertEqual(hardware.decide(manifest, timed)["outcome"], "rejected")
        hosted = fixture("hosted.receipt.json")
        plan = hardware.decide(fixture("hosted.manifest.json"), hosted)
        self.assertEqual(plan["outcome"], "rejected")
        self.assertTrue(any("spec/tb.v:40" in reason for reason in plan["reasons"]))

    def test_an_unsupported_width_reports_unsupported(self):
        manifest = fixture("unsupported-width.manifest.json")
        plan = hardware.decide(manifest, None)
        self.assertEqual(plan["outcome"], "unsupported")
        self.assertTrue(any("width 48 is unsupported" in reason for reason in plan["reasons"]))

    def test_exact_integers_above_two_to_the_fifty_three_keep_their_value(self):
        receipt = fixture("combinational.receipt.json")
        self.assertEqual(receipt["observed_values"]["int64_max"], 18446744073709551615)
        self.assertEqual(receipt["observed_values"]["above_2_53"], 9007199254740993)
        encoded = json.dumps(receipt)
        self.assertIn("18446744073709551615", encoded)
        self.assertIn("9007199254740993", encoded)

    def test_the_published_command_admits_one_complete_receipt(self):
        binary = ROOT / "target/debug/compiler-lab"
        if not binary.exists():
            self.skipTest("Build the compiler-lab binary first")
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(
                [binary, "validate", "hardware", "--out", Path(directory) / "accepted",
                 "--manifest", FIXTURES / "combinational.manifest.json",
                 "--receipt", FIXTURES / "combinational.receipt.json"],
                capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads((Path(directory) / "accepted" / "report.json").read_text())
            self.assertEqual(report["admission"]["state"], "accepted")
            self.assertIn("did not execute a simulator", report["trust_boundary"])
            inspected = subprocess.run(
                [binary, "validate", "hardware", "--out", Path(directory) / "inspect",
                 "--manifest", FIXTURES / "combinational.manifest.json"],
                capture_output=True, text=True, check=False)
            self.assertEqual(inspected.returncode, 1, inspected.stderr)
            inspection = json.loads((Path(directory) / "inspect" / "report.json").read_text())
            self.assertEqual(inspection["admission"]["state"], "inspection_only")
            renamed = fixture("combinational.receipt.json")
            renamed["subject"]["contract_id"] = "another-contract"
            renamed_path = Path(directory) / "renamed.receipt.json"
            renamed_path.write_text(json.dumps(renamed))
            rejected = subprocess.run(
                [binary, "validate", "hardware", "--out", Path(directory) / "renamed",
                 "--manifest", FIXTURES / "combinational.manifest.json",
                 "--receipt", renamed_path],
                capture_output=True, text=True, check=False)
            self.assertEqual(rejected.returncode, 1, rejected.stderr)
            rejection = json.loads((Path(directory) / "renamed" / "report.json").read_text())
            self.assertEqual(rejection["admission"]["state"], "rejected")


if __name__ == "__main__":
    unittest.main()

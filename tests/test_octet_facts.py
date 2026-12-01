"""Comparator controls. No test represents a compiler collection run."""

import json
import shutil
import tempfile
import unittest
from pathlib import Path

from validation.octet_facts import run as qualification

LANE = qualification.HERE

TARGET = "aarch64-apple-darwin"
EDGE = "direct-call:fixture::run->fixture::inner::helper"
GENERIC = "instance:fixture::wrap::<u32>"
SPAN = "mir-terminator-spans:fixture::inner::helper"


class OctetFactsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.baseline = self.lab_control("baseline", "a" * 40)
        self.candidate = self.lab_control("candidate", "b" * 40)

    def workspace(self, attempt):
        workspace = attempt / "workspace"
        workspace.mkdir(parents=True)
        for name, path in qualification.INPUTS.items():
            shutil.copyfile(path, workspace / name)
        return workspace

    def lab_control(self, name, commit):
        attempt = self.root / name
        workspace = self.workspace(attempt)
        # The retained receipt supplies the real v1 record shape and observations.
        # This copy changes the options and the session identities for controls.
        record = qualification.read_json(LANE.parent / "smir_extract" / "receipt.json")["record"]
        record["options"] = qualification.lab_options(TARGET)
        qualification.save_json(attempt / "lab.stdout", record)
        qualification.save_json(attempt / "capture.json", {
            "schema": qualification.CAPTURE, "producer": "lab", "outcome": "success",
            "fixture_control": True, "binding": qualification.scope(workspace, TARGET),
            "tools": {"collect": {"outcome": "success"}}, "compiler_commit": commit,
            "extractor_sha256": qualification.EXTRACTOR_SHA256,
            "collector_sha256": "c" * 64, "sysroot": {"target_rlibs": {"libcore.rlib": "d" * 64}},
        })
        return attempt

    def mutate_record(self, attempt, change):
        path = attempt / "lab.stdout"
        record = qualification.read_json(path)
        change(record)
        path.write_text(json.dumps(record))

    def compare(self):
        return qualification.compare(self.baseline, self.candidate)

    def test_matches_inventory_without_qualifying_controls(self):
        report = self.compare()
        self.assertTrue(report["agrees_with_inventory"])
        self.assertTrue(report["fixture_control"])
        self.assertFalse(report["qualified"])
        candidate = report["candidate"]
        for key in (EDGE, GENERIC, "definition:fixture::wrap", SPAN):
            self.assertEqual(candidate["facts"][key]["state"], "observed")
        self.assertIn(["fixture::run", "fixture::foreign"], candidate["supplemental"]["opaque_calls"])
        self.assertEqual(candidate["raw_files_sha256"]["lab.stdout"], qualification.file_digest(self.candidate / "lab.stdout"))
        self.assertEqual(report["differences"], [])

    def test_qualified_call_does_not_match_same_name_in_other_module(self):
        def replace(record):
            run = next(item for item in record["items"] if item["name"] == "fixture::run")
            helper = next(item for item in record["items"] if item["name"] == "fixture::inner::helper")
            record["items"].append({**helper, "name": "fixture::other::helper"})
            run["calls"] = run["calls"].replace("fixture::inner::helper", "fixture::other::helper")

        self.mutate_record(self.candidate, replace)
        report = self.compare()
        self.assertFalse(report["agrees_with_inventory"])
        self.assertEqual(report["differences"], [{"key": EDGE, "expected": True,
            "baseline": {"state": "observed", "value": True}, "candidate": {"state": "missing"},
            "cross_revision_difference": True}])

    def test_missing_call_in_both_pins_is_not_agreement(self):
        def remove(record):
            run = next(item for item in record["items"] if item["name"] == "fixture::run")
            run["calls"] = run["calls"].replace("fixture::inner::helper,", "")

        for attempt in (self.baseline, self.candidate):
            self.mutate_record(attempt, remove)
        report = self.compare()
        self.assertFalse(report["agrees_with_inventory"])
        self.assertEqual(report["differences"][0]["key"], EDGE)
        self.assertFalse(report["differences"][0]["cross_revision_difference"])

    def test_generic_definition_cannot_replace_a_concrete_instance(self):
        self.mutate_record(self.candidate, lambda record: record.update(instances=[
            item for item in record["instances"] if item["definition"] != "fixture::wrap"]))
        report = self.compare()
        self.assertEqual(report["candidate"]["facts"]["definition:fixture::wrap"]["state"], "observed")
        self.assertEqual(report["candidate"]["facts"][GENERIC]["state"], "missing")
        self.assertFalse(report["agrees_with_inventory"])

    def test_changed_span_is_a_fact_difference(self):
        self.mutate_record(self.candidate, lambda record: next(
            item for item in record["items"] if item["name"] == "fixture::inner::helper"
        ).update(spans="3:15;4:6"))
        report = self.compare()
        self.assertEqual(report["differences"][0]["key"], SPAN)
        self.assertTrue(report["differences"][0]["cross_revision_difference"])

    def test_wrong_phase_does_not_report_revision_drift(self):
        self.mutate_record(self.candidate, lambda record: record.update(mir_phase="built"))
        report = self.compare()
        self.assertEqual(report["candidate"]["outcome"], "incompatible-inputs")
        self.assertIn("incompatible MIR phases", report["problems"])
        self.assertFalse(any(row["cross_revision_difference"] for row in report["differences"]))

    def test_changed_source_does_not_report_revision_drift(self):
        with (self.candidate / "workspace" / "fixture.rs").open("a") as stream:
            stream.write("\n// source control\n")
        report = self.compare()
        self.assertEqual(report["candidate"]["outcome"], "incompatible-inputs")
        self.assertFalse(any(row["cross_revision_difference"] for row in report["differences"]))

    def test_invalid_record_is_not_a_missing_shard(self):
        (self.candidate / "lab.stdout").write_text('{"schema":1, "schema":1}')
        report = self.compare()
        self.assertEqual(report["candidate"]["outcome"], "invalid-evidence")
        self.assertIn("duplicate JSON field", report["candidate"]["detail"])

    def test_missing_lab_shard_and_unavailable_collector_are_distinct(self):
        (self.candidate / "lab.stdout").unlink()
        report = self.compare()
        self.assertEqual(report["candidate"]["outcome"], "missing-shards")
        self.assertEqual(report["candidate"]["shards"]["missing"], ["fixture"])
        metadata = self.candidate / "capture.json"
        capture = qualification.read_json(metadata)
        capture.update(outcome="unavailable", tools={"compiler": {"outcome": "unavailable"}})
        metadata.write_text(json.dumps(capture))
        report = self.compare()
        self.assertEqual(report["candidate"]["outcome"], "unavailable")
        self.assertNotIn("shards", report["candidate"])
        self.assertFalse(report["qualified"])

    def test_missing_expected_octet_shard_is_not_a_missing_fact(self):
        attempt = self.root / "octet-control"
        workspace = self.workspace(attempt)
        unit = {field: "a" * 64 for field in ("unit_id", "source_blake3", "toolchain_blake3",
            "collector_blake3", "policy_blake3", "invocation_blake3")}
        unit.update(package_name="fixture", package_version="0.1.0", target_name="fixture", target_kind="lib",
            source_path="fixture.rs", crate_types=["rlib"], target_triple=TARGET, role="domain-core",
            features=[], default_features=False)
        capture = {"schema": qualification.CAPTURE, "producer": "octet", "outcome": "success",
            "fixture_control": True, "binding": qualification.scope(workspace, TARGET),
            "collector_revision": qualification.OCTET_SOURCE_REV, "tools": {}}
        qualification.save_json(attempt / "capture.json", capture)
        context = workspace / ".octet" / "compiler-architecture" / "collector-context.json"
        context.parent.mkdir(parents=True)
        qualification.save_json(context, {"schema_version": "octet-compiler-architecture-collector-context/v3",
            "selected_units": [{"rustc_crate_name": "fixture", "test_configuration": False, "unit": unit}]})
        report = qualification.compare(self.baseline, attempt)
        self.assertEqual(report["candidate"]["outcome"], "missing-shards")
        self.assertEqual(report["candidate"]["shards"]["missing"], [unit["unit_id"]])
        self.assertEqual(report["candidate"]["facts"][EDGE]["state"], "not-assessed")
        self.assertFalse(report["qualified"])

    def test_octet_static_reference_is_not_a_mir_call_or_instance(self):
        source = qualification.INPUTS["fixture.rs"].read_bytes()
        paths = {"run": "pub fn run", "helper": "pub fn helper", "site": "inner::helper(2)"}
        spans = []
        for name, token in paths.items():
            start = source.index(token.encode())
            spans.append({"span_id": name, "origin": {"kind": "workspace", "source_path": "fixture.rs"},
                "byte_start": start, "byte_end": start + len(token),
                "line_start": source[:start].count(b"\n") + 1, "column_start": len(source[:start].rsplit(b"\n", 1)[-1]),
                "from_expansion": False})
        facts = [{"kind": "item", "fact_id": "item-" + name, "item_id": name, "span_id": name,
                  "qualified_path": path, "item_kind": "function", "origin_crate": "fixture"}
                 for name, path in (("run", "fixture::run"), ("helper", "fixture::inner::helper"))]
        facts.append({"kind": "call", "fact_id": "call", "caller_item_id": "run", "callee_item_id": "helper",
                      "span_id": "site", "resolved_definition": "fixture::inner::helper", "dispatch": "static"})
        values, _, supplemental = qualification.projection.octet({"facts": facts, "spans": spans, "unknowns": []}, source)
        self.assertEqual(values, {"definition:fixture::run": True, "definition:fixture::inner::helper": True})
        self.assertEqual(supplemental["hir_static_references"], {"fixture::run->fixture::inner::helper": [[30, 29]]})
        self.assertNotIn(EDGE, values)
        self.assertNotIn(GENERIC, values)


if __name__ == "__main__":
    unittest.main()

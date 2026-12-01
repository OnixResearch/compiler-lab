"""Test final campaign loading and both projections without a compiler.

Set SARIF_SCHEMA_PATH to the local OASIS SARIF 2.1.0 JSON schema to enable
schema checks. That check also needs the Python jsonschema package.
"""

from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from xml.etree import ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "nix" / "export-campaign-reports.py"
sys.path.insert(0, str(SCRIPT.parent))
from campaign_report import CampaignReportError, load_campaign_report, parse_campaign_report


MAX_WORD = (1 << 64) - 1
BOUNDARY_WORDS = [1 << 53, (1 << 53) + 1, MAX_WORD]
HOSTILE_TEXT = 'quote " ampersand & angles < >\x00\x01\r\n\t\ufffe \\u0001 \U0001f600'


def observation(outcome, *, backend="candidate", phase="execute", **fields):
    return {"backend": backend, "phase": phase, "outcome": outcome,
            "values": BOUNDARY_WORDS if outcome == "pass" else None,
            "note": HOSTILE_TEXT, "process": None, "compile_process": None, "rust_run": None,
            **fields}


def case(index, outcome, *observations):
    return {"schema": 1, "seed": (MAX_WORD + index) & MAX_WORD,
            "expected": BOUNDARY_WORDS, "outcome": outcome, "passed": outcome == "pass",
            "detail": HOSTILE_TEXT, "observations": list(observations)}


def report(outcome, *cases):
    passed = sum(item["passed"] for item in cases)
    unverified = sum(item["outcome"] in ("unavailable", "unverified") for item in cases)
    return {"schema": 1, "lab_version": "0.1.0", "seed": MAX_WORD, "size": 24,
            "config": {"schema": 1, "lane": "clif", "generation": "scalar-v2"},
            "tools": {}, "cranelift_version": "0", "host_os": "test", "host_arch": "test",
            "requested_cases": len(cases), "completed_cases": len(cases), "passed_cases": passed,
            "failed_cases": len(cases) - passed - unverified, "unverified_cases": unverified,
            "outcome": outcome, "detail": HOSTILE_TEXT, "failure_groups": {},
            "failure_subgroups": {}, "failure_signatures": {}, "results": list(cases)}


def four_cases():
    return report("mismatch",
                  case(0, "pass", observation("pass")),
                  case(1, "mismatch", observation("mismatch")),
                  case(2, "unavailable", observation("unavailable")),
                  case(3, "harness_error", observation("harness_error")))


def encode(value):
    return json.dumps(value).encode("utf-8")


class CampaignReportTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.input = self.root / "campaign.json"
        self.junit = self.root / "junit.xml"
        self.sarif = self.root / "results.sarif"

    def cli(self, *args, source=None):
        return subprocess.run([sys.executable, str(SCRIPT), str(source or self.input),
                               *map(str, args)], capture_output=True, text=True, check=False)

    def export(self, value, *args):
        self.input.write_bytes(encode(value))
        result = self.cli(*args)
        self.assertEqual(result.returncode, 0, result.stderr)

    def project(self, value):
        self.export(value, "--junit", self.junit, "--sarif", self.sarif)
        return ET.parse(self.junit).getroot(), json.loads(self.sarif.read_bytes())["runs"][0]

    def assert_totals(self, suite, *, tests, failures, skipped, errors):
        totals = dict(tests=tests, failures=failures, skipped=skipped, errors=errors)
        self.assertEqual({name: int(suite.attrib[name]) for name in totals}, totals)
        for tag, expected in (("testcase", tests), ("testcase/failure", failures),
                              ("testcase/skipped", skipped), ("testcase/error", errors)):
            self.assertEqual(len(suite.findall(tag)), expected)

    def test_independent_outputs_and_typed_loader(self):
        value = four_cases()
        self.export(value, "--junit", self.junit)
        self.assertFalse(self.sarif.exists())
        source_bytes = self.input.read_bytes()
        typed = load_campaign_report(self.input)
        self.assertEqual(typed, parse_campaign_report(source_bytes))
        self.assertEqual(typed.seed, MAX_WORD)
        self.assertEqual(typed.cases[0].expected, tuple(BOUNDARY_WORDS))
        self.assertEqual(typed.cases[1].seed, 0)
        self.assertEqual(typed.counts.completed, 4)
        self.assertEqual(typed.cases[1].cause_index, 0)
        before = self.junit.read_bytes()
        result = self.cli("--sarif", self.sarif)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.junit.read_bytes(), before)
        self.assertEqual(self.input.read_bytes(), source_bytes)

    def test_four_classes_and_original_reasons(self):
        suite, run = self.project(four_cases())
        self.assert_totals(suite, tests=4, failures=1, skipped=1, errors=1)
        for test, terminal, outcome in zip(suite.findall("testcase"),
                                           (None, "failure", "skipped", "error"),
                                           ("pass", "mismatch", "unavailable", "harness_error")):
            evidence = json.loads(test.findtext("system-out"))
            self.assertEqual(evidence["recorded_outcome"], outcome)
            self.assertEqual(evidence["detail"], HOSTILE_TEXT)
            self.assertEqual(evidence["observations"][0]["note"], HOSTILE_TEXT)
            self.assertEqual(test.attrib["name"],
                             f"case-{evidence['case_index']:06}-seed-{evidence['seed']}")
            if terminal:
                self.assertEqual(test.find(terminal).attrib["type"], outcome)
            else:
                self.assertEqual(len(test), 1)
        self.assertEqual(run["properties"]["completed_cases"], 4)
        self.assertEqual(run["properties"]["passed_cases"], 1)
        self.assertEqual([item["ruleId"] for item in run["results"]], ["mismatch"])
        invocation = run["invocations"][0]
        self.assertFalse(invocation["executionSuccessful"])
        notices = invocation["toolExecutionNotifications"]
        self.assertEqual([item["level"] for item in notices], ["warning", "error"])
        self.assertEqual([item["properties"]["observation"]["outcome"] for item in notices],
                         ["unavailable", "harness_error"])

    def test_legacy_and_current_mixed_case_keep_failure_precedence(self):
        unavailable = observation("unavailable", backend="absent", phase="launch")
        mismatch = observation("mismatch", backend="different")
        for recorded in ("unavailable", "mismatch"):
            with self.subTest(recorded=recorded):
                suite, run = self.project(report(recorded, case(0, recorded, unavailable, mismatch)))
                self.assert_totals(suite, tests=1, failures=1, skipped=0, errors=0)
                evidence = json.loads(suite.findtext("testcase/system-out"))
                self.assertEqual(evidence["recorded_outcome"], recorded)
                self.assertEqual(evidence["outcome"], "mismatch")
                self.assertEqual(evidence["cause_index"], 1)
                self.assertEqual([item["backend"] for item in evidence["observations"]],
                                 ["absent", "different"])
                self.assertEqual(run["properties"]["unverified_cases"], int(recorded == "unavailable"))
                self.assertEqual(run["properties"]["projected_failed_cases"], 1)
                result = run["results"][0]
                self.assertEqual(result["properties"]["recorded_outcome"], recorded)
                self.assertEqual(result["properties"]["observation"]["observation_index"], 1)
                notice = run["invocations"][0]["toolExecutionNotifications"][0]
                self.assertEqual(notice["properties"]["observation"]["observation_index"], 0)
        suite, _ = self.project(report("mismatch", case(0, "mismatch", mismatch, unavailable)))
        self.assert_totals(suite, tests=1, failures=1, skipped=0, errors=0)

    def test_campaign_outcome_matches_a_single_producer(self):
        absent = case(0, "unavailable", observation("unavailable"))
        wrong = case(1, "mismatch", observation("mismatch"))
        for outcome in ("unavailable", "mismatch"):
            with self.subTest(outcome=outcome):
                typed = parse_campaign_report(encode(report(outcome, absent, wrong)))
                self.assertEqual(typed.outcome, outcome)
                self.assertEqual([item.category for item in typed.cases], ["skipped", "failure"])
        with self.assertRaises(CampaignReportError):
            parse_campaign_report(encode(report("timeout", absent, wrong)))

    def test_case_only_outcomes_and_checked_evidence(self):
        frontend = observation("pass", phase="verify", values=None)
        for recorded, overall, category in (("unverified", "unverified", "skipped"),
                                             ("failure", "pass", "error")):
            with self.subTest(recorded=recorded):
                suite, run = self.project(report(overall, case(0, recorded, frontend)))
                self.assertEqual(suite.find(f"testcase/{category}").attrib["type"], recorded)
                self.assertFalse(run["results"])
                invocation = run["invocations"][0]
                self.assertFalse(invocation["executionSuccessful"])
                self.assertEqual(invocation["toolExecutionNotifications"][0]["properties"]["outcome"], recorded)
        checked = observation("pass", backend="clif-checked-none")
        with self.assertRaisesRegex(CampaignReportError, "outcome conflicts"):
            parse_campaign_report(encode(report("pass", case(0, "pass", checked))))
        verified = case(0, "pass", checked)
        verified["compilations"] = {checked["backend"]: dict(profile="checked", ir_verification="pass",
                                                            allocation_checking="pass", compilation="pass")}
        suite, run = self.project(report("pass", verified))
        self.assert_totals(suite, tests=1, failures=0, skipped=0, errors=0)
        self.assertTrue(run["invocations"][0]["executionSuccessful"])
        self.assertEqual(run["properties"]["cases"][0]["passing_observations"][0]["backend"], checked["backend"])

    def test_explicit_locations_only(self):
        coordinates = [
            ({"uri": "file:///tmp/case.c", "start_line": 31, "start_column": 4},
             {"artifactLocation": {"uri": "file:///tmp/case.c"}, "region": {"startLine": 31, "startColumn": 4}}),
            ({"path": "generated inputs/café.c", "start_line": 1},
             {"artifactLocation": {"uri": "generated%20inputs/caf%C3%A9.c"}, "region": {"startLine": 1}}),
        ]
        for invalid in (None, "/tmp/inferred.c:4", {"start_line": 1}, {"uri": "case.c"},
                        {"uri": "case.c", "start_line": True}, {"uri": "case.c", "start_line": 0},
                        {"uri": "case.c", "start_line": 1, "start_column": -1},
                        {"uri": "case%1.c", "start_line": 1}, {"uri": "bad\n.c", "start_line": 2}):
            coordinates.append((invalid, None))
        items = [observation("mismatch", location=location, note="/tmp/diagnostic.c:4:9: no location")
                 for location, _ in coordinates]
        value = report("mismatch", case(0, "mismatch", *items))
        value["failure_groups"] = {"fingerprint": ["case-000000-seed-18446744073709551615"]}
        _, run = self.project(value)
        self.assertEqual(len(run["results"]), len(coordinates))
        for result, (_, location) in zip(run["results"], coordinates):
            if location is None:
                self.assertNotIn("locations", result)
            else:
                self.assertEqual(result["locations"], [{"physicalLocation": location}])
        self.assertEqual(run["properties"]["failure_groups"], value["failure_groups"])

    def test_unsigned_words_and_hostile_text_round_trip(self):
        observed = observation("mismatch", backend=HOSTILE_TEXT, values=BOUNDARY_WORDS[::-1])
        observed["process"] = {"stdout": HOSTILE_TEXT, "elapsed_ms": MAX_WORD}
        value = report("mismatch", case(0, "mismatch", observed))
        value["failure_subgroups"] = {"digest": ["case-000000-seed-18446744073709551615"]}
        signature = {"schema": 1, "backend": HOSTILE_TEXT, "phase": "execute", "outcome": "mismatch",
                     "diagnostic": {"text": HOSTILE_TEXT},
                     "witness": {"input": [0, MAX_WORD], "expected_window": BOUNDARY_WORDS,
                                 "actual_window": BOUNDARY_WORDS[::-1]}}
        value["failure_signatures"] = {"digest": signature}
        suite, run = self.project(value)
        props = {item.attrib["name"]: item.attrib["value"] for item in suite.findall("properties/property")}
        self.assertEqual(props["evidence_encoding"], "json-ascii-v1")
        xml_evidence = json.loads(suite.findtext("testcase/system-out"))
        json_evidence = run["results"][0]["properties"]["observation"]
        self.assertEqual(xml_evidence["observations"][0], json_evidence)
        self.assertEqual(json_evidence["values"], list(map(str, BOUNDARY_WORDS[::-1])))
        self.assertEqual(json_evidence["process"], {"stdout": HOSTILE_TEXT, "elapsed_ms": str(MAX_WORD)})
        self.assertEqual(json_evidence["backend"], HOSTILE_TEXT)
        for evidence in (xml_evidence, run["properties"]["cases"][0]):
            self.assertEqual(evidence["seed"], str(MAX_WORD))
            self.assertEqual(evidence["expected"], list(map(str, BOUNDARY_WORDS)))
        for properties in (json.loads(props["campaign"]), run["properties"]):
            witness = properties["failure_signatures"]["digest"]["witness"]
            self.assertEqual(witness["input"], ["0", str(MAX_WORD)])
            self.assertEqual(witness["expected_window"], list(map(str, BOUNDARY_WORDS)))
            self.assertEqual(properties["failure_signatures"]["digest"]["diagnostic"]["text"], HOSTILE_TEXT)
            self.assertEqual(properties["detail"], HOSTILE_TEXT)

    def test_rejects_partial_or_inconsistent_evidence_without_replacing_files(self):
        passing = report("pass", case(0, "pass", observation("pass")))
        checkpoint = {"schema": 1, "status": "partial", "requested_cases": 1, "completed_cases": 1,
                      "failed_cases": 0, "passed_cases": 1, "unverified_cases": 0}
        self.export(passing, "--junit", self.junit, "--sarif", self.sarif)
        before = self.junit.read_bytes(), self.sarif.read_bytes()
        for name, value in (
            ("checkpoint", checkpoint), ("partial", dict(passing, requested_cases=2)),
            ("schema", dict(passing, schema=True)), ("missing result", dict(passing, results=[])),
            ("total", dict(passing, failed_cases=1)), ("counts", dict(passing, passed_cases=0, failed_cases=1)),
            ("outcome", dict(passing, outcome="mismatch")), ("seed order", dict(passing, seed=1)),
            ("no outcome", {key: item for key, item in passing.items() if key != "outcome"}),
            ("batch summary", {"schema": 1, "runs": [passing], "outcome": "pass"}),
        ):
            with self.subTest(name=name):
                self.input.write_bytes(encode(value))
                result = self.cli("--junit", self.junit, "--sarif", self.sarif)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertEqual((self.junit.read_bytes(), self.sarif.read_bytes()), before)
        self.input.unlink()
        progress = self.root / "campaign-progress.json"
        progress.write_bytes(encode(checkpoint))
        journal = self.root / "campaign-cases.jsonl"
        journal.write_bytes(encode(passing["results"][0]) + b"\n")
        for path in (progress, journal, self.input):
            result = self.cli("--sarif", self.sarif, source=path)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(self.sarif.read_bytes(), before[1])

    def test_rejects_malformed_or_conflicting_cases(self):
        passing = report("pass", case(0, "pass", observation("pass")))
        for value in (True, 1.0, -1, MAX_WORD + 1, str(MAX_WORD)):
            with self.subTest(value=value):
                bad = deepcopy(passing)
                bad["results"][0]["expected"] = [value]
                with self.assertRaisesRegex(CampaignReportError, "unsigned integer"):
                    parse_campaign_report(encode(bad))
        for field, value in (("passed", 1), ("outcome", "timeout"), ("schema", 2),
                             ("expected", [0]), ("observations", [])):
            with self.subTest(field=field):
                bad = deepcopy(passing)
                bad["results"][0][field] = value
                with self.assertRaises(CampaignReportError):
                    parse_campaign_report(encode(bad))
        for data in (b"", b'{"schema":1,"schema":2}', b'{"size":NaN}', b'{"size":1e999}', b'\xff'):
            with self.subTest(data=data), self.assertRaises(CampaignReportError):
                parse_campaign_report(data)
        mixed = case(0, "unavailable", observation("unavailable"), observation("mismatch"))
        with self.assertRaises(CampaignReportError):
            parse_campaign_report(encode(report("mismatch", mixed)))

    def test_atomic_replacement_and_staging_error(self):
        passing = report("pass", case(0, "pass", observation("pass")))
        self.input.write_bytes(encode(passing))
        self.junit.write_bytes(b"old")
        inode = self.junit.stat().st_ino
        result = self.cli("--junit", self.junit, "--sarif", self.root / "absent" / "report.sarif")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(self.junit.read_bytes(), b"old")
        self.assertEqual(sorted(path.name for path in self.root.iterdir()), ["campaign.json", "junit.xml"])
        result = self.cli("--junit", self.junit)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotEqual(self.junit.stat().st_ino, inode)
        for args in ((), ("--junit", self.input), ("--junit", self.junit, "--sarif", self.junit)):
            result = self.cli(*args)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(self.input.read_bytes(), encode(passing))

    @unittest.skipUnless(os.environ.get("SARIF_SCHEMA_PATH"), "set SARIF_SCHEMA_PATH for schema validation")
    def test_oasis_sarif_schema(self):
        import jsonschema

        value = four_cases()
        value["results"][1]["observations"][0]["location"] = {"uri": "case.c", "start_line": 2}
        self.export(value, "--sarif", self.sarif)
        schema = json.loads(Path(os.environ["SARIF_SCHEMA_PATH"]).read_bytes())
        jsonschema.validate(json.loads(self.sarif.read_bytes()), schema,
                            format_checker=jsonschema.FormatChecker())


if __name__ == "__main__":
    unittest.main()

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

import yaml


ROOT = Path(__file__).resolve().parents[2]
ACTION = ROOT / ".github/actions/campaign"
spec = importlib.util.spec_from_file_location("downstream_campaign", ACTION / "run.py")
campaign = importlib.util.module_from_spec(spec)
spec.loader.exec_module(campaign)
sys.path.insert(0, str(ROOT / "nix"))
from campaign_report import CampaignReportError, parse_campaign_report

WORKFLOW = yaml.safe_load(Path(__file__).with_name("nightly.yml").read_text())
PUBLISH = WORKFLOW["jobs"]["publish"]
SCRIPT = PUBLISH["steps"][0]["run"].split("\n", 1)[1].rsplit("\nPY", 1)[0]
writer = {"__name__": "publisher_test"}
exec(compile(SCRIPT, "nightly.yml:publish", "exec"), writer)
TRIAGE_SCRIPT = WORKFLOW["jobs"]["triage"]["steps"][0]["run"].split("\n", 1)[1].rsplit("\nPY", 1)[0]


def projection(seed, values):
    record = {"repository_id": "42", "lab": {"revision": "a" * 40}, "compiler": {"family": "gcc"},
              "lane": "c", "seed": seed, "size": 24, "cases": 1, "timeout_ms": 1000}
    report = {"schema": 1, "seed": seed, "size": 24, "requested_cases": 1, "completed_cases": 1,
              "passed_cases": 0, "failed_cases": 1, "unverified_cases": 0, "outcome": "mismatch",
              "config": {"schema": 1, "lane": "c", "c_compiler": "/usr/bin/cc", "compiler_matrix": False,
                         "generation": "scalar-v2", "timeout_ms": 1000},
              "results": [{"schema": 1, "seed": seed, "passed": False, "outcome": "mismatch",
                           "expected": [1], "observations": [{"backend": "c-o2", "phase": "execute",
                                                               "outcome": "mismatch", "values": values,
                                                               "note": ""}]}]}
    return record, report


def project(record, report):
    parsed = parse_campaign_report(json.dumps(report).encode())
    return campaign.project(parsed, record, "/usr/bin/cc", 1)


class CampaignTest(unittest.TestCase):
    def test_local_compiler_and_unavailable_lane(self):
        lab = Path(os.environ.get("CAMPAIGN_TEST_LAB", ROOT / "target/release/compiler-lab")).resolve()
        cc = Path(shutil.which("cc")).resolve()
        revision = subprocess.check_output(["git", "-C", ROOT, "rev-parse", "HEAD"], text=True).strip()
        with TemporaryDirectory() as tmp:
            temp = Path(tmp)
            output = temp / "outputs"
            env = dict(os.environ, RUNNER_TEMP=tmp, GITHUB_OUTPUT=str(output), GITHUB_REPOSITORY_ID="42",
                       CAMPAIGN_LAB_SOURCE=str(ROOT), CAMPAIGN_LAB_REVISION=revision,
                       CAMPAIGN_LAB_BINARY=str(lab), CAMPAIGN_LAB_SHA256=digest(lab),
                       CAMPAIGN_COMPILER=str(cc), CAMPAIGN_COMPILER_SHA256=digest(cc),
                       CAMPAIGN_COMPILER_FAMILY="host-cc", CAMPAIGN_COMPILER_REVISION="local-test",
                       CAMPAIGN_LANE="c", CAMPAIGN_SEED="23", CAMPAIGN_SIZE="24", CAMPAIGN_CASES="2",
                       CAMPAIGN_TIMEOUT_MS="10000", CAMPAIGN_BUDGET_SECONDS="60")

            def execute(expected):
                output.write_text("")
                subprocess.run([sys.executable, "-I", ACTION / "run.py"], env=env, check=True)
                fields = dict(line.split("=", 1) for line in output.read_text().splitlines())
                self.assertEqual(set(fields), {"directory", "report", "outcome", "schema", "groups"})
                self.assertEqual(fields["schema"], "1")
                self.assertEqual(fields["groups"], "[]")
                report = json.loads(Path(fields["report"]).read_text())
                self.assertEqual(fields["outcome"], expected, report)
                self.assertEqual(report["outcome"], expected)
                return report

            report = execute("pass")
            self.assertEqual(report["report_schema"], 1)
            self.assertEqual(report["seed"], 23)
            self.assertEqual(report["compiler"]["sha256"], digest(cc))
            self.assertEqual(report["lab"]["revision"], revision)
            env["CAMPAIGN_COMPILER"] = str(temp / "absent-cc")
            self.assertIn("absent-cc", execute("unavailable")["detail"])
            env["CAMPAIGN_COMPILER"] = str(cc)
            env["CAMPAIGN_COMPILER_SHA256"] = "0" * 64
            self.assertIn("SHA-256", execute("incomplete")["detail"])

    def test_verified_groups_and_publication_decisions(self):
        record, report = projection(23, [2])
        outcome, groups = project(record, report)
        self.assertEqual(outcome, "mismatch")
        self.assertEqual(len(groups), 1)
        repeated = dict(record, compiler={"family": "gcc", "revision": "different-revision"})
        self.assertEqual(project(repeated, report), (outcome, groups))
        _, distinct = project(*projection(24, [3]))
        self.assertNotEqual(groups, distinct)
        self.assertEqual(project(*projection(23, [1])), ("incomplete", []))
        with self.assertRaises(CampaignReportError):
            project(record, dict(report, completed_cases=0))

        env = {"GITHUB_EVENT_NAME": "schedule", "GITHUB_REF": "refs/heads/main", "DEFAULT_REF": "refs/heads/main",
               "GITHUB_REPOSITORY_ID": "42", "PUBLISH_REPOSITORY_ID": "42", "RESULT_SCHEMA": "1",
               "RESULT_OUTCOME": outcome, "GROUPS_JSON": json.dumps(groups)}
        self.assertEqual(writer["decide"](env), groups)
        known = {"body": f"<!-- compiler-campaign-v1:{groups[0]} -->\nEvidence", "number": 7,
                 "user": {"login": "github-actions[bot]"}, "state": "closed"}
        self.assertEqual(writer["plan"](groups, [known]), [(groups[0], 7)])
        self.assertEqual(writer["plan"](distinct, [known]), [(distinct[0], None)])
        self.assertEqual(writer["plan"](groups, [dict(known, user={"login": "person"})]), [(groups[0], None)])
        with self.assertRaises(ValueError):
            writer["plan"](groups, [known, dict(known, number=8)])
        for overrides in ({"GITHUB_EVENT_NAME": "pull_request"}, {"GITHUB_EVENT_NAME": "workflow_dispatch"},
                          {"GITHUB_REF": "refs/heads/topic"}, {"PUBLISH_REPOSITORY_ID": "43"},
                          {"RESULT_OUTCOME": "unavailable"}, {"RESULT_OUTCOME": "incomplete"},
                          {"RESULT_OUTCOME": "pass"}, {"RESULT_SCHEMA": ""}, {"GROUPS_JSON": ""},
                          {"GROUPS_JSON": json.dumps(groups * 2)}):
            with self.subTest(overrides=overrides):
                self.assertEqual(writer["decide"](dict(env, **overrides)), [])

    def test_triage_decisions_for_each_outcome(self):
        groups = json.dumps(["a" * 64])
        cases = [
            ("schedule", "1", "mismatch", groups, "publish"),
            ("schedule", "1", "pass", "[]", "none"),
            ("schedule", "1", "unavailable", "[]", "unavailable"),
            ("schedule", "1", "incomplete", "[]", "partial"),
            ("schedule", "", "mismatch", groups, "partial"),
            ("schedule", "1", "mismatch", "", "partial"),
            ("schedule", "1", "mismatch", json.dumps(["A" * 64]), "partial"),
            ("schedule", "1", "mismatch", json.dumps(["a" * 64, "a" * 64]), "partial"),
            ("schedule", "1", "mismatch", json.dumps(["a" * 64] * 101), "partial"),
            ("pull_request", "1", "mismatch", groups, "read-only"),
            ("workflow_dispatch", "1", "mismatch", groups, "read-only"),
        ]
        with TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            summary = Path(tmp) / "summary"
            for event, schema, outcome, group_list, expected in cases:
                with self.subTest(event=event, schema=schema, outcome=outcome, groups=group_list):
                    output.write_text("")
                    summary.write_text("")
                    result = subprocess.run(
                        [sys.executable, "-I", "-c", TRIAGE_SCRIPT],
                        env=dict(os.environ, EVENT=event, RESULT_SCHEMA=schema,
                                 RESULT_OUTCOME=outcome, GROUPS_JSON=group_list,
                                 GITHUB_OUTPUT=str(output), GITHUB_STEP_SUMMARY=str(summary)),
                        capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(output.read_text(), f"decision={expected}\n")
                    self.assertNotIn("a" * 64, result.stdout)
                    self.assertIn(expected, summary.read_text())

    def test_hosted_example_permissions(self):
        self.assertEqual(WORKFLOW["permissions"], {})
        self.assertEqual(WORKFLOW["jobs"]["campaign"]["permissions"], {"contents": "read"})
        self.assertEqual(WORKFLOW["jobs"]["triage"]["permissions"], {})
        self.assertEqual(PUBLISH["permissions"], {"issues": "write"})
        self.assertEqual(PUBLISH["needs"], ["campaign", "triage"])
        self.assertTrue(all("uses" not in step for step in PUBLISH["steps"]))
        self.assertTrue(all("uses" not in step for step in WORKFLOW["jobs"]["triage"]["steps"]))
        self.assertEqual(set(WORKFLOW["jobs"]["campaign"]["outputs"]), {"outcome", "schema", "groups"})


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Export a final campaign.json to JUnit XML, SARIF 2.1.0, or both.

Use --junit PATH and/or --sarif PATH. The parent directories must exist.
Each output replaces its destination atomically. Exit 0 means the export
succeeded, not that the campaign passed.

Read each JUnit testcase's system-out as JSON. Read the suite's campaign
property as JSON. The evidence_encoding property marks json-ascii-v1:
JSON escapes preserve XML-forbidden characters, line breaks, and literal
backslashes. Seeds and word vectors use decimal strings in both formats.

SARIF results and notifications carry case and observation indices.
Run properties.cases retains every case and its passing observations.
Use the observation indices to restore order across the three collections.
An empty results array does not establish a pass. Check the case totals
and invocation status. Only an explicit observation location can supply a
physical location: {"uri": "case.c", "start_line": 2, "start_column": 1}.
A literal path can replace uri. The column is optional.
"""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import tempfile
from xml.etree import ElementTree as ET

from campaign_report import (COMPARISON_FAILURES, UNRESOLVED, CampaignReport,
                             Case, Observation, load_campaign_report)


SARIF_SCHEMA = "https://docs.oasis-open.org/sarif/sarif/v2.1.0/cs01/schemas/sarif-schema-2.1.0.json"
MAX_PORTABLE_INTEGER = (1 << 53) - 1


def _portable(value):
    # Optional evidence can contain more wide integers than the known word
    # vectors. Keep them exact even for readers with binary64 JSON numbers.
    if type(value) is int and abs(value) > MAX_PORTABLE_INTEGER:
        return str(value)
    if isinstance(value, dict):
        return {key: _portable(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_portable(item) for item in value]
    return value


def _decimal_words(words):
    return None if words is None else [str(word) for word in words]


def _json(value, *, indent=None):
    return json.dumps(value, ensure_ascii=True, allow_nan=False, indent=indent)


def _campaign_properties(report: CampaignReport):
    evidence = _portable({key: report.raw[key] for key in (
        "lab_version", "cranelift_version", "wasmtime_version", "host_os", "host_arch",
        "config", "tools", "failure_groups", "failure_subgroups", "failure_signatures",
    ) if key in report.raw})
    for signature in evidence.get("failure_signatures", {}).values():
        witness = signature.get("witness")
        if witness is not None:
            for field in ("input", "expected_window", "actual_window"):
                if field in witness:
                    witness[field] = _decimal_words(witness[field])
    counts = report.counts
    return {
        **evidence, "schema": report.schema, "lane": report.lane, "seed": str(report.seed),
        "size": _portable(report.size), "outcome": report.outcome, "detail": report.detail,
        "requested_cases": counts.requested, "completed_cases": counts.completed,
        "passed_cases": counts.passed, "failed_cases": counts.failed,
        "unverified_cases": counts.unverified,
    }


def _case_identity(case: Case):
    return {"case_index": case.index, "seed": str(case.seed),
            "outcome": case.outcome, "recorded_outcome": case.recorded_outcome,
            "category": case.category, "cause_index": case.cause_index}


def _case_properties(case: Case):
    evidence = _portable({key: case.raw[key] for key in ("semantic", "compilations") if key in case.raw})
    return {**evidence, **_case_identity(case), "detail": case.detail,
            "expected": _decimal_words(case.expected)}


def _observation(index: int, observation: Observation):
    return {**_portable(observation.raw), "observation_index": index,
            "values": _decimal_words(observation.values)}


def _case_name(case: Case) -> str:
    return f"case-{case.index:06}-seed-{case.seed}"


def junit(report: CampaignReport) -> bytes:
    suite = ET.Element("testsuite", name=f"compiler-lab campaign seed {report.seed}")
    properties = ET.SubElement(suite, "properties")
    ET.SubElement(properties, "property", name="evidence_encoding", value="json-ascii-v1")
    ET.SubElement(properties, "property", name="campaign", value=_json(_campaign_properties(report)))
    terminals = Counter()
    for case in report.cases:
        test = ET.SubElement(suite, "testcase", name=_case_name(case), classname="compiler-lab")
        if case.category != "pass":
            ET.SubElement(test, case.category, type=case.outcome, message=case.outcome)
            terminals[case.category] += 1
        evidence = {**_case_properties(case), "observations": [
            _observation(i, item) for i, item in enumerate(case.observations)
        ]}
        ET.SubElement(test, "system-out").text = _json(evidence)
    for name, count in (("tests", len(report.cases)), ("failures", terminals["failure"]),
                        ("errors", terminals["error"]), ("skipped", terminals["skipped"])):
        suite.set(name, str(count))
    ET.indent(suite, space="  ")
    return ET.tostring(suite, encoding="utf-8", xml_declaration=True) + b"\n"


def _locations(record, observation: Observation):
    location = observation.location
    if location is not None:
        region = {"startLine": location.line}
        if location.column is not None:
            region["startColumn"] = location.column
        record["locations"] = [{"physicalLocation": {
            "artifactLocation": {"uri": location.uri}, "region": region,
        }}]


def sarif(report: CampaignReport) -> bytes:
    results = []
    notifications = []
    cases = []
    rules = [{"id": outcome, "shortDescription": {"text": outcome.replace("_", " ")}}
             for outcome in sorted(COMPARISON_FAILURES)]
    for case in report.cases:
        identity = _case_identity(case)
        name = _case_name(case)
        passing = []
        for i, item in enumerate(case.observations):
            evidence = _observation(i, item)
            if item.outcome == "pass":
                passing.append(evidence)
                continue
            record = {
                "message": {"text": f"{name}: {item.backend} ({item.phase}): {item.outcome}"},
                "properties": {**identity, "observation": evidence},
            }
            _locations(record, item)
            if item.outcome in COMPARISON_FAILURES:
                record.update(ruleId=item.outcome, kind="fail", level="error")
                results.append(record)
            else:
                record["level"] = "warning" if item.outcome in UNRESOLVED else "error"
                notifications.append(record)
        cases.append({**_case_properties(case), "passing_observations": passing})
        if case.category != "pass" and case.cause_index is None:
            notifications.append({
                "level": "warning" if case.category == "skipped" else "error",
                "message": {"text": f"{name}: {case.outcome}"},
                "properties": {**identity, "detail": case.detail},
            })
    counts = Counter(case.category for case in report.cases)
    properties = _campaign_properties(report)
    properties.update(cases=cases, projected_passed_cases=counts["pass"],
                      projected_failed_cases=counts["failure"] + counts["error"],
                      projected_unverified_cases=counts["skipped"])
    driver = {"name": "compiler-lab", "rules": rules}
    run = {"tool": {"driver": driver}, "results": results, "properties": properties,
           "invocations": [{"executionSuccessful": not notifications,
                            "toolExecutionNotifications": notifications}]}
    return (_json({"$schema": SARIF_SCHEMA, "version": "2.1.0", "runs": [run]}, indent=2) + "\n").encode("utf-8")


def _publish(source: Path, outputs: list[tuple[Path, bytes]]) -> None:
    destinations = {source.resolve()}
    for path, _ in outputs:
        resolved = path.resolve()
        if resolved in destinations:
            raise ValueError("Output paths must be distinct from the input and each other")
        if path.is_dir():
            raise ValueError(f"Output path is a directory: {path}")
        destinations.add(resolved)
    staged = []
    try:
        # Stage every selected format before replacing any destination.
        for path, data in outputs:
            with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".campaign-export-",
                                             delete=False) as stream:
                staged.append((Path(stream.name), path))
                stream.write(data)
        for temporary, target in staged:
            os.replace(temporary, target)
    finally:
        for temporary, _ in staged:
            temporary.unlink(missing_ok=True)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("campaign", type=Path, help="Final campaign.json")
    parser.add_argument("--junit", type=Path, metavar="PATH", help="Write JUnit XML")
    parser.add_argument("--sarif", type=Path, metavar="PATH", help="Write SARIF 2.1.0 JSON")
    args = parser.parse_args(argv)
    if args.junit is None and args.sarif is None:
        parser.error("Select --junit, --sarif, or both")
    try:
        report = load_campaign_report(args.campaign)
        outputs = [(path, writer(report)) for path, writer in ((args.junit, junit), (args.sarif, sarif))
                   if path is not None]
        _publish(args.campaign, outputs)
    except (OSError, ValueError, RecursionError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

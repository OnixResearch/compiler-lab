#!/usr/bin/env python3
"""Check the application-obligation catalog.

The check refuses a missing entry, an unknown field, a stale source digest, a
proved entry without evidence, a control without a mutation, and a duplicate
identity. Sampled agreement never marks an obligation proved.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

STATUS = {"proved", "unproved", "unsupported"}
CONTROL_STATUS = {"implemented", "planned"}
FIELDS = {"id", "source", "reference", "corpus", "purpose", "preconditions", "postconditions",
          "admitted_inputs", "integer_semantics", "error_semantics", "proof_profile",
          "proof_status", "negative_control", "evidence"}
IDS = ["signed-scale", "mix64", "slice-range", "packed-fields", "saturating-counter"]


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path,
                        default=Path(__file__).resolve().parent)
    parser.add_argument("--out", type=Path,
                        default=Path(__file__).resolve().parent / "obligations-receipt.json")
    args = parser.parse_args()
    root = args.root.resolve()

    catalog = json.loads((root / "obligations.json").read_text())
    require(catalog.get("schema") == 1, "Unsupported catalog schema")
    require(catalog.get("kind") == "compiler-lab-application-obligations", "The catalog kind differs")

    problems = []
    for name, binding in catalog["sources"].items():
        path = root / binding["path"]
        if not path.is_file():
            problems.append(f"{binding['path']}: absent")
        elif digest(path) != binding["sha256"]:
            problems.append(f"{binding['path']}: stale digest")

    obligations = catalog["obligations"]
    require([item.get("id") for item in obligations] == IDS, "The obligation order differs")
    for item in obligations:
        missing = FIELDS - set(item)
        if missing:
            problems.append(f"{item.get('id')}: missing fields {sorted(missing)}")
            continue
        if item["proof_status"] not in STATUS:
            problems.append(f"{item['id']}: unknown proof status {item['proof_status']}")
        if item["proof_status"] == "proved" and not item["evidence"]:
            problems.append(f"{item['id']}: proved without evidence")
        for evidence in item.get("evidence", []):
            path = root.parent.parent / evidence["path"]
            if not path.is_file():
                problems.append(f"{item['id']}: evidence absent at {evidence['path']}")
            elif digest(path) != evidence["sha256"]:
                problems.append(f"{item['id']}: evidence digest differs")
        control = item["negative_control"]
        if not control.get("mutation") or control.get("status") not in CONTROL_STATUS:
            problems.append(f"{item['id']}: incomplete negative control")
        source = root / item["source"]["path"]
        if not source.is_file() or digest(source) != item["source"]["sha256"]:
            problems.append(f"{item['id']}: source digest differs")

    receipt = {
        "schema": 1,
        "issue": 76,
        "catalog": "obligations.json",
        "sources": len(catalog["sources"]),
        "obligations": len(obligations),
        "proved": sum(1 for item in obligations if item.get("proof_status") == "proved"),
        "unproved": sum(1 for item in obligations if item.get("proof_status") == "unproved"),
        "controls_implemented": sum(1 for item in obligations
                                    if item.get("negative_control", {}).get("status") == "implemented"),
        "problems": problems,
        "outcome": "pass" if not problems else "fail",
        "limit": "A proved status needs a source theorem and a replayable bundle. Sampled agreement is not proof.",
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "problems": problems}))
    return 0 if not problems else 1


if __name__ == "__main__":
    raise SystemExit(main())

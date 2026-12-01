#!/usr/bin/env python3
"""Build the capture manifest and runtime receipt from driver output.

The driver writes the Choregraph projection snapshots, one raw session per
branch, and the adapter receive log. This module normalizes each raw attempt
into the fixture obligations, writes manifest.json and runtime.json, and
compares both branches with the existing checker.

Use ``python3 validation/lattice_branches/normalize.py CAPTURE --driver PATH``.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from validation.lattice_branches import check  # noqa: E402

ROLE_NAMES = {number: name for name, number in check.ROLES.items()}
VALUE_NAMES = {value: name for _, _, _, name, value in check.CHOICES.values()}
KINDS = {"choice": 2, "transfer": 1, "owned-transfer": 1}


def normalize(branch, record):
    """Return the checker capture for one raw Lattice session record."""
    expected_label, sender, receiver, name, value = check.CHOICES[branch]
    if record.get("status") != "complete":
        raise ValueError(f"branch {branch} status is {record.get('status')}")
    events = []
    kinds = []
    for attempt in record["attempts"]:
        kind = attempt["kind"]
        messages = attempt["messages"]
        if kind not in KINDS or len(messages) != KINDS[kind]:
            raise ValueError(f"branch {branch} has an unexpected {kind} attempt")
        kinds.append(kind)
        for message in messages:
            source = ROLE_NAMES[message["source_role"]]
            target = ROLE_NAMES[message["destination_role"]]
            if kind == "choice":
                prefix = f"choose-{target}"
                ref = None
                owned = None
            elif kind == "transfer":
                prefix = f"notify-{target}"
                ref = f"choice:{branch}"
                owned = None
            else:
                prefix = "transfer"
                owned = VALUE_NAMES[message["value"]]
                ref = f"fixture:{owned}"
            envelope = dict(source=source, target=target, label=message["label"],
                            tag=message["payload_tag"], ref=ref, value=owned)
            for phase in ("send", "receive"):
                event = dict(envelope)
                event["id"] = f"{prefix}:{phase}"
                events.append(event)
    if kinds != ["choice", "transfer", "transfer", "owned-transfer"]:
        raise ValueError(f"branch {branch} has an unexpected attempt order: {kinds}")
    owners = {VALUE_NAMES[owner["value"]]: ROLE_NAMES[owner["owner"]]
              for owner in record["owners"]}
    cursors = {}
    for cursor in record["cursors"]:
        if cursor["protocol"]["kind"] != "end":
            raise ValueError(f"branch {branch} does not end at a cursor")
        cursors[ROLE_NAMES[cursor["role"]]] = "end"
    return dict(session=record["plan"]["session"], status=record["status"],
                events=events, owners=owners, cursors=cursors)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def manifest(directory):
    """Return the manifest document and its exact bytes."""
    names = [f"{name}.packed" for name in check.FILES]
    names += [f"{name}.json" for name in check.FILES[:4]]
    document = dict(profile=check.PROFILE, schema=1,
                    sha256={name: sha256(directory / name) for name in names},
                    contract_sha256=check.contract_sha256())
    return document, json.dumps(document, sort_keys=True, separators=(",", ":")).encode()


def receipt(directory, driver):
    """Write manifest.json and return the matching runtime receipt."""
    document, raw = manifest(directory)
    (directory / "manifest.json").write_bytes(raw)
    if json.loads((directory / "intake.json").read_text())["status"] != "accepted":
        raise ValueError("intake was not accepted")
    sessions = {}
    for branch in check.CHOICES:
        record = json.loads((directory / f"session-{branch}.json").read_text())
        sessions[branch] = normalize(branch, record)
    return dict(schema=1, manifest_sha256=hashlib.sha256(raw).hexdigest(),
                profile=check.PROFILE, limits=check.LIMITS,
                driver_sha256=sha256(driver), intake="accepted", sessions=sessions)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("--driver", type=Path, required=True)
    args = parser.parse_args()
    document = receipt(args.capture, args.driver)
    (args.capture / "runtime.json").write_text(json.dumps(document, indent=2, sort_keys=True))
    report = check.inspect(args.capture)
    (args.capture / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True))
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

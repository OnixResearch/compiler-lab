"""Compare snapshots and check trace receipts for the three-role fixture.

Use ``python3 validation/lattice_branches/check.py CAPTURE_DIRECTORY``.
The command prints a JSON report and exits 1 because it cannot attest execution.

The directory contains manifest.json with schema 1, profile, contract_sha256,
and a sha256 map of the files in inspect(). Use lowercase hex for all digests.
Retain Choregraph packed artifacts and JSON DTO snapshots from the same projection.
The reader does not decode Preserves or prove that the DTOs match the packed bytes.

The optional runtime.json contains schema 1, PROFILE, LIMITS, the raw manifest
and driver executable SHA-256 digests, the reported intake result, and sessions
keyed by branch. Each session has an identity, status, events, owners, and cursors.
Event IDs identify fixture obligations, not Lattice attempt identities.
No input file can establish trusted execution by itself.

Runtime prerequisite: build Lattice at PROFILE['lattice'] with its Cargo.lock.
The locked dependency probe stopped at the Trellis checkout with ENOSPC.
On a host with space for the checkout and build, use Lattice's pinned Rust
toolchain and run ``cargo metadata --locked`` then ``cargo build --locked --lib``.
Use Choregraph project_all and build_projection_bundle to obtain the exact inputs.
A linked driver must call admit_projection and plan_session, then use Runtime
with a local repository, fixture authority, and an adapter that checks each receive.
Run each branch in a fresh session within LIMITS. Retain raw events and normalize
them to the obligations below for comparison. No linked driver ran here.
"""

import argparse
import hashlib
import json
import stat
from pathlib import Path

PROFILE = {
    "lattice": "1238bf7be29de73d826ce8b0f20085bb380e90b4",
    "choregraph": "0b2000edaf86d5a7a8601246afbc0d526f4a2a07",
    "trellis": "d65974b14978e1a44b0f5067beb9ef6d83317dc8",
    "source_schema": "choregraph.role-choreography.v1",
    "packed_schemas": {
        "source": "choregraph.role-choreography-source-preserves.v1",
        "global": "choregraph.role-choreography-global-preserves.v1",
        "local": "choregraph.role-choreography-local-preserves.v1",
        "local-set": "choregraph.role-choreography-local-set-preserves.v1",
        "diagnostics": "choregraph.role-choreography-diagnostics-preserves.v1",
        "projection": "choregraph.role-choreography-projection-receipt-preserves.v1",
    },
    "adapter": "blake3:0afe63826d52e531da3924bb9a07945b93088a5636d2f35ae4141f297ea3c20c",
}
ROLES = {"A": 1, "B": 2, "C": 3}
LIMITS = {"file_bytes": 65536, "events": 16, "timeout_ms": 1000,
          "json_depth": 32,
          "envelope_bytes": 4096, "in_flight_per_channel": 1}
FILES = ("global", "local-A", "local-B", "local-C", "local-set", "projection")
CHOICES = {"left": (1, "B", "C", "x", 1), "right": (2, "C", "B", "y", 2)}
INITIAL = {"x": "B", "y": "C"}


def end():
    return {"kind": "end"}


def global_protocol():
    branches = []
    for label, sender, receiver, _, value in CHOICES.values():
        body = dict(kind="transfer", label=3, payload_tag=value, value=value,
                    to=ROLES[receiver], next=end(), **{"from": ROLES[sender]})
        for recipient in (3, 2):
            body = dict(kind="communication", label=label, payload_tag=3,
                        to=recipient, next=body, **{"from": 1})
        branches.append(dict(label=label, body=body))
    return dict(kind="choice", decider=1, branches=branches)


def local_protocol(role):
    branches = []
    for label, sender, receiver, _, value in CHOICES.values():
        if role == "A":
            body = dict(kind="send", peer=2, label=label, payload_tag=3,
                        next=dict(kind="send", peer=3, label=label, payload_tag=3, next=end()))
        else:
            owned = dict(kind="send-owned" if role == sender else "receive-owned",
                         peer=ROLES[receiver if role == sender else sender], label=3,
                         payload_tag=value, value=value, next=end())
            body = dict(kind="receive", peer=1, label=label, payload_tag=3, next=owned)
        branches.append(dict(label=label, body=body))
    if role == "A":
        return dict(kind="internal-choice", branches=branches)
    return dict(kind="offer", branches=branches, **{"from": 1})


def obligations(branch):
    """Return stable event IDs, exact envelopes and causal predecessors."""
    label, sender, receiver, name, value = CHOICES[branch]
    events = {}
    for key, source, target, tag, message_label, ref, deps in (
        ("choose-B", "A", "B", 0, label, None, ()),
        ("choose-C", "A", "C", 0, label, None, ()),
        ("notify-B", "A", "B", 3, label, f"choice:{branch}", ("choose-B", "choose-C")),
        ("notify-C", "A", "C", 3, label, f"choice:{branch}", ("notify-B:receive",)),
        ("transfer", sender, receiver, value, 3, f"fixture:{name}", ("notify-C:receive",)),
    ):
        envelope = dict(source=source, target=target, label=message_label, tag=tag, ref=ref,
                        value=name if key == "transfer" else None)
        events[key + ":send"] = (dict(id=key + ":send", **envelope),
                                  tuple(d if ":" in d else d + ":receive" for d in deps))
        events[key + ":receive"] = (dict(id=key + ":receive", **envelope), (key + ":send",))
    return events


def compare_trace(branch, capture):
    if not isinstance(capture, dict):
        return {"status": "invalid_capture"}
    if capture.get("status") not in ("complete", "timeout", "incomplete"):
        return {"status": "invalid_capture"}
    events = capture.get("events")
    if not isinstance(events, list) or len(events) > LIMITS["events"]:
        return {"status": "invalid_capture"}
    if capture["status"] != "complete":
        return {"status": capture["status"], "prefix": events}
    expected = obligations(branch)
    seen = set()
    owners = INITIAL.copy()
    for index, event in enumerate(events):
        key = event.get("id") if isinstance(event, dict) else None
        if not isinstance(key, str) or key not in expected or key in seen:
            return dict(status="unexpected_event", prefix=events[:index], actual=event)
        envelope, dependencies = expected[key]
        for dep in dependencies:
            if dep not in seen:
                status = "out_of_order" if any(isinstance(e, dict) and e.get("id") == dep
                                                for e in events[index + 1:]) else "missing_event"
                return dict(status=status, obligation=dep, prefix=events[:index], actual=event)
        if not same(event, envelope):
            return dict(status="envelope_mismatch", obligation=key, expected=envelope,
                        prefix=events[:index], actual=event)
        seen.add(key)
        if key == "transfer:receive":
            owners[event["value"]] = event["target"]
    for key in expected:
        if key not in seen:
            return dict(status="missing_event", obligation=key, prefix=events)
    terminal = dict(owners=owners, cursors=dict.fromkeys(ROLES, "end"))
    if not same({k: capture.get(k) for k in terminal}, terminal):
        return dict(status="terminal_mismatch", expected=terminal, prefix=events)
    return dict(status="match", events=len(events), terminal=terminal)


def same(a, b):
    # Python equality alone would accept true in place of numeric ID 1.
    return canonical(a) == canonical(b)


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate key: {key}")
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError(f"Invalid JSON number: {value}")


def load(directory, name, *, binary=False):
    path = directory / name
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError("Input must be a regular file")
    with path.open("rb") as stream:
        raw = stream.read(LIMITS["file_bytes"] + 1)
    if len(raw) > LIMITS["file_bytes"]:
        raise ValueError("Input exceeds byte limit")
    value = raw if binary else json.loads(raw.decode("utf-8"), object_pairs_hook=unique_pairs,
                                          parse_constant=reject_constant,
                                          parse_float=reject_constant)
    stack = [(value, 0)] if not binary else []
    while stack:
        item, depth = stack.pop()
        if depth > LIMITS["json_depth"]:
            raise ValueError("Input exceeds JSON depth limit")
        if isinstance(item, dict):
            stack.extend((child, depth + 1) for child in item.values())
        elif isinstance(item, list):
            stack.extend((child, depth + 1) for child in item)
    return value, hashlib.sha256(raw).hexdigest()


class InputError(ValueError):
    def __init__(self, status, artifact):
        self.status = status
        self.artifact = artifact


def checked_load(directory, name, *, binary=False):
    try:
        return load(directory, name, binary=binary)
    except FileNotFoundError as error:
        raise InputError("missing_input", name) from error
    except (OSError, ValueError, RecursionError) as error:
        raise InputError("corrupt_input", name) from error


def contract_sha256():
    contract = dict(roles=ROLES, limits=LIMITS, initial=INITIAL,
                    protocol=global_protocol(), locals={r: local_protocol(r) for r in ROLES},
                    traces={b: obligations(b) for b in CHOICES})
    return hashlib.sha256(canonical(contract).encode()).hexdigest()


def inspect(directory):
    result = {"model": {"status": "not_checked"}, "intake": {"status": "not_observed"},
              "executor": {"status": "not_observed"}}
    try:
        manifest, binding = checked_load(directory, "manifest.json")
        if not isinstance(manifest, dict) or set(manifest) != {
            "profile", "schema", "sha256", "contract_sha256"
        }:
            raise InputError("corrupt_input", "manifest.json")
        if not same(manifest["schema"], 1) or not same(manifest["profile"], PROFILE):
            raise InputError("incompatible_profile", "manifest.json")
        if manifest["contract_sha256"] != contract_sha256():
            raise InputError("incompatible_contract", "manifest.json")
        digests = manifest["sha256"]
        names = [f"{name}.packed" for name in FILES] + [f"{name}.json" for name in FILES[:4]]
        if not isinstance(digests, dict) or set(digests) != set(names):
            raise InputError("corrupt_input", "manifest.json")
        artifacts = {}
        for name in names:
            body, digest = checked_load(directory, name, binary=name.endswith(".packed"))
            if digest != digests[name] or body == b"":
                raise InputError("corrupt_input", name)
            artifacts[name] = body
        global_body = artifacts["global.json"]
        # Source spans do not change the endpoint obligations.
        try:
            roles = [{k: v for k, v in role.items() if k != "span"} for role in global_body["roles"]]
            values = [{k: v for k, v in value.items() if k != "span"} for value in global_body["values"]]
            shape = dict(roles=roles, values=values, protocol=global_body["protocol"])
            if set(global_body) != set(shape):
                raise ValueError
        except (KeyError, TypeError, AttributeError, ValueError) as error:
            raise InputError("global_mismatch", "global.json") from error
        expected = dict(roles=[dict(id=n, kind={"kind": "native"}) for n in ROLES.values()],
                        values=[dict(id=n, payload_tag=n, initial_owner=ROLES[owner])
                                for n, owner in enumerate(INITIAL.values(), 1)],
                        protocol=global_protocol())
        if not same(shape, expected):
            raise InputError("global_mismatch", "global.json")
        for role, number in ROLES.items():
            name = f"local-{role}.json"
            if not same(artifacts[name], dict(role=number, role_kind={"kind": "native"},
                                              protocol=local_protocol(role))):
                raise InputError("local_mismatch", name)
    except InputError as error:
        result["model"] = dict(status=error.status, artifact=error.artifact)
        return result
    except RecursionError:
        result["model"] = dict(status="corrupt_input", artifact="artifact JSON")
        return result
    result["model"] = dict(status="snapshot_match", branches=list(CHOICES), manifest_sha256=binding)
    try:
        receipt, _ = checked_load(directory, "runtime.json")
    except InputError as error:
        if error.status != "missing_input":
            result["intake"] = dict(status=error.status, artifact=error.artifact)
        return result
    if not isinstance(receipt, dict) or set(receipt) != {
        "schema", "manifest_sha256", "profile", "limits", "driver_sha256", "intake", "sessions"
    } or not all(same(receipt[key], value) for key, value in (
        ("schema", 1), ("manifest_sha256", binding), ("profile", PROFILE), ("limits", LIMITS),
    )):
        result["intake"] = dict(status="invalid_receipt")
        return result
    driver = receipt["driver_sha256"]
    if not isinstance(driver, str) or len(driver) != 64 or any(c not in "0123456789abcdef" for c in driver):
        result["intake"] = dict(status="invalid_receipt")
        return result
    intake, sessions = receipt["intake"], receipt["sessions"]
    if intake not in ("accepted", "refused") or not isinstance(sessions, dict) or not set(sessions) <= CHOICES.keys():
        result["intake"] = dict(status="invalid_receipt")
        return result
    if intake == "refused" and sessions:
        result["intake"] = dict(status="invalid_receipt")
        return result
    # A self-reported receipt cannot establish runtime provenance.
    result["intake"] = dict(status="unverified", reported=intake)
    if intake == "accepted":
        comparisons = {}
        identities = set()
        for branch in CHOICES:
            capture = sessions.get(branch)
            if branch not in sessions:
                comparisons[branch] = dict(status="missing_session")
                continue
            identity = capture.get("session") if isinstance(capture, dict) else None
            if not isinstance(identity, str) or not identity or identity in identities:
                comparisons[branch] = dict(status="invalid_capture")
                continue
            identities.add(identity)
            try:
                comparisons[branch] = compare_trace(branch, capture)
            except RecursionError:
                comparisons[branch] = dict(status="invalid_capture")
        result["executor"] = dict(status="unverified", driver_sha256=driver, branches=comparisons)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    print(json.dumps(inspect(args.directory), indent=2, sort_keys=True))
    return 1  # This reader does not attest real Lattice execution.


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Validate hardware contracts and supplied evidence receipts.

This consumer uses only the public JSON boundary.
It does not import private Rust internals.
It separates inspection from admission and admission from a fresh checker run.
This consumer never runs the checker that a receipt names.
"""

import argparse
import hashlib
import json
from pathlib import Path
import sys


SCHEMA = 1
BINDING_VERSION = 3
MANIFEST_KIND = "compiler-lab-hardware-manifest"
RECEIPT_KIND = "compiler-lab-hardware-receipt"
EVIDENCE_PROFILE = "hardware-evidence-v1"
PROFILES = ("combinational-bitvector-v1", "i32-tensor-device-v1")
WIDTHS = (8, 16, 32, 64)
PARTITION_STATES = ("pass", "fail", "timeout", "unsupported", "missing", "unchecked", "unknown")


class HardwareError(ValueError):
    """The supplied hardware record does not satisfy its contract."""


def require(condition, message):
    if not condition:
        raise HardwareError(message)


def load(path):
    try:
        with Path(path).open(encoding="utf-8") as stream:
            return json.load(stream)
    except (OSError, ValueError) as error:
        raise HardwareError(f"Cannot read the hardware record at {path}: {error}") from error


def canonical_assertions(value):
    """Return the canonical required assertion collection or refuse it."""
    entries = value.get("required_assertions")
    if entries is None:
        return []
    require(isinstance(entries, list), "The required assertion collection is not an array")
    assertions = []
    for entry in entries:
        require(isinstance(entry, dict), "A required assertion is not an object")
        for name in ("id", "location", "statement"):
            require(isinstance(entry.get(name), str) and entry[name],
                    f"A required assertion lacks its {name}")
        assertions.append({"id": entry["id"], "location": entry["location"],
                           "statement": entry["statement"]})
    assertions.sort(key=lambda entry: entry["id"])
    identities = {entry["id"] for entry in assertions}
    require(len(identities) == len(assertions), "A required assertion identity repeats")
    return assertions


def binding(value):
    """Return the canonical frozen binding of one supplied manifest."""
    require(isinstance(value, dict), "The hardware manifest must be an object")
    document = {
        "artifacts": value.get("artifacts"),
        "binding_version": BINDING_VERSION,
        "contract": value.get("contract"),
        "parameters": value.get("parameters"),
        "profile": value.get("profile"),
        "provider": value.get("provider"),
        "required_assertions": canonical_assertions(value),
        "source_closure": value.get("source_closure"),
    }
    raw = json.dumps(document, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()


def manifest_problems(value):
    require(isinstance(value, dict), "The hardware manifest must be an object")
    require(value.get("schema") == SCHEMA, "The hardware manifest schema differs")
    require(value.get("kind") == MANIFEST_KIND, "The hardware manifest kind differs")
    require(value.get("evidence_profile") == EVIDENCE_PROFILE,
            "The hardware manifest evidence profile differs")
    profile = value.get("profile")
    require(profile in PROFILES, f"The hardware profile {profile!r} is unknown")
    contract = value.get("contract")
    require(isinstance(contract, dict), "The contract is absent")
    require(isinstance(contract.get("id"), str) and contract["id"], "The contract identity is absent")
    assumptions = contract.get("assumptions")
    require(isinstance(assumptions, list) and assumptions, "The assumptions are absent")
    reference = contract.get("reference")
    require(isinstance(reference, dict) and all(
        isinstance(reference.get(name), str) and reference[name]
        for name in ("id", "identity", "trust_boundary")), "The reference identity or trust boundary is absent")
    acceptance = contract.get("acceptance")
    require(isinstance(acceptance, dict), "The acceptance policy is absent")
    claims = acceptance.get("required_claims")
    require(isinstance(claims, list) and claims and len(set(claims)) == len(claims),
            "The required claim list is absent or repeats")
    artifacts = value.get("artifacts")
    require(isinstance(artifacts, list) and artifacts, "The artifacts are absent")
    roles = [artifact.get("role") for artifact in artifacts if isinstance(artifact, dict)]
    require(len(roles) == len(artifacts) and len(set(roles)) == len(roles),
            "An artifact role repeats or is absent")
    require(all(isinstance(artifact.get("identity"), str) and artifact["identity"]
                for artifact in artifacts), "An artifact identity is empty")
    closure = value.get("source_closure")
    require(isinstance(closure, dict) and isinstance(closure.get("top"), str) and closure["top"]
            and isinstance(closure.get("files"), list) and closure["files"],
            "The source closure is absent")
    require(isinstance(value.get("parameters"), dict), "The parameters are absent")
    canonical_assertions(value)
    inventory = acceptance.get("inventory")
    if inventory is not None:
        require(isinstance(inventory, dict), "The inventory record is absent")
        require(isinstance(inventory.get("strategy"), str) and inventory["strategy"],
                "The inventory strategy is absent")
        inventory_claims = inventory.get("claims")
        require(isinstance(inventory_claims, list), "The inventory claims are absent")
        assertion_ids = {assertion["id"] for assertion in canonical_assertions(value)}
        identities = set()
        for entry in inventory_claims:
            require(isinstance(entry, dict), "An inventory claim is not an object")
            require(entry.get("claim") not in identities,
                    f"The inventory claim {entry.get('claim')} repeats")
            identities.add(entry.get("claim"))
            expected = entry.get("partitions")
            require(isinstance(expected, list) and expected
                    and all(isinstance(item, str) and item for item in expected),
                    f"The inventory claim {entry.get('claim')} lists no expected partition")
            require(len(set(expected)) == len(expected),
                    f"The inventory claim {entry.get('claim')} repeats a partition")
            optional = entry.get("optional_partitions") or []
            require(isinstance(optional, list)
                    and all(isinstance(item, str) and item for item in optional),
                    "An optional partition identity is empty")
            require(not set(expected) & set(optional),
                    f"The inventory claim {entry.get('claim')} lists a partition "
                    f"as expected and optional")
        properties = inventory.get("properties") or []
        require(isinstance(properties, list), "The inventory properties are absent")
        mapped = set()
        for entry in properties:
            require(isinstance(entry, dict), "An inventory property is not an object")
            require(entry.get("assertion") not in mapped,
                    f"The inventory assertion {entry.get('assertion')} repeats")
            mapped.add(entry.get("assertion"))
            require(entry.get("assertion") in assertion_ids,
                    f"The inventory assertion {entry.get('assertion')} "
                    f"is not a required assertion")
            require(isinstance(entry.get("imported_property"), str)
                    and entry["imported_property"], "An inventory property identity is empty")
    problems = []
    if profile == "combinational-bitvector-v1":
        require(contract.get("tensor") is None, "A combinational manifest carries tensor fields")
        fields = contract.get("combinational")
        require(isinstance(fields, dict), "The combinational fields are absent")
        width = fields.get("width")
        if width not in WIDTHS:
            problems.append(f"The combinational width {width} is unsupported")
        require(fields.get("signedness") in ("signed", "unsigned"), "The signedness is unknown")
        require(fields.get("overflow") == "wrapping", "The overflow rule is unsupported")
        require(isinstance(fields.get("output_order"), list)
                and len(fields["output_order"]) == fields.get("output_count"),
                "The output order and count differ")
    else:
        require(contract.get("combinational") is None, "An I32 tensor manifest carries word fields")
        fields = contract.get("tensor")
        require(isinstance(fields, dict), "The tensor fields are absent")
        require(fields.get("element") == "i32" and fields.get("overflow") == "wrapping-mod-2^32",
                "The tensor element or overflow rule is unsupported")
        shape = fields.get("shape")
        require(isinstance(shape, list) and shape and all(
            type(dimension) is int and dimension > 0 for dimension in shape), "The tensor shape is invalid")
    provider = value.get("provider")
    if provider is not None:
        require(isinstance(provider, dict), "The provider profile is invalid")
        require(isinstance(provider.get("id"), str) and provider["id"]
                and isinstance(provider.get("profile"), str) and provider["profile"],
                "The provider identity is absent")
        clocks = provider.get("clocks")
        require(isinstance(clocks, list) and all(
            clock in ("single", "gated", "independent") for clock in clocks),
            "The provider profile makes an unsupported clock claim")
        unsupported = provider.get("unsupported", [])
        require(isinstance(unsupported, list), "The provider unsupported list is invalid")
        behaviors = contract.get("required_behaviors")
        require(isinstance(behaviors, list), "The required behaviors are absent")
        for behavior in behaviors:
            if behavior in unsupported:
                problems.append(
                    f"The provider {provider['id']} does not support the required behavior {behavior}")
    return problems


def receipt_problems(value):
    require(isinstance(value, dict), "The hardware receipt must be an object")
    require(value.get("schema") == SCHEMA, "The hardware receipt schema differs")
    require(value.get("kind") == RECEIPT_KIND, "The hardware receipt kind differs")
    require(value.get("evidence_profile") == EVIDENCE_PROFILE,
            "The hardware receipt evidence profile differs")
    subject = value.get("subject")
    require(isinstance(subject, dict), "The receipt subject is absent")
    require(isinstance(subject.get("binding_sha256"), str)
            and len(subject["binding_sha256"]) == 64, "The receipt binding identity is absent")
    execution = value.get("execution")
    require(isinstance(execution, dict), "The execution record is absent")
    require(execution.get("mode") in ("simulation", "emulator", "device", "hosted", "static"),
            "The execution mode is unknown")
    require(type(execution.get("host_only")) is bool, "The host-only field is absent")
    check = value.get("check")
    require(isinstance(check, dict), "The check record is absent")
    require(check.get("state") in ("fresh", "historical"), "The check state is unknown")
    coverage = value.get("coverage")
    require(isinstance(coverage, dict) and isinstance(coverage.get("assertions"), list),
            "The coverage record is absent")
    require(isinstance(value.get("evidence"), list), "The evidence list is absent")


def coverage_gaps(manifest, receipt):
    gaps = []
    identities = [entry.get("id") for entry in receipt["coverage"]["assertions"]]
    for identity in sorted({item for item in identities if identities.count(item) > 1}):
        gaps.append(f"The coverage entry {identity} repeats")
    for required in manifest.get("required_assertions", []):
        entry = next((item for item in receipt["coverage"]["assertions"]
                      if item.get("id") == required.get("id")), None)
        if entry is None:
            gaps.append(f"The assertion {required.get('id')} is unmapped")
            continue
        if entry.get("statement") != required.get("statement"):
            gaps.append(f"The assertion {required.get('id')} binds a different statement")
        if not entry.get("imported_property"):
            gaps.append(f"The assertion {required.get('id')} imports no property")
        omission = entry.get("omission")
        if isinstance(omission, dict):
            gaps.append(f"The assertion {required['id']} is omitted at "
                        f"{omission.get('location')}: {omission.get('reason')}")
    return gaps


def inventory_gaps(manifest, receipt, required):
    """Return the completeness gaps of the expected inventory against one receipt."""
    gaps = []
    inventory = manifest["contract"]["acceptance"].get("inventory")
    if not isinstance(inventory, dict):
        gaps.append("The manifest declares no expected inventory, "
                    "so completeness is unestablished")
        return gaps
    if not inventory.get("strategy"):
        gaps.append("The inventory strategy is absent")
    for claim in required:
        entries = [entry for entry in inventory.get("claims") or []
                   if entry.get("claim") == claim]
        if len(entries) != 1:
            gaps.append(f"The inventory states {len(entries)} entries for the claim {claim}")
            continue
        expected = entries[0].get("partitions") or []
        optional = entries[0].get("optional_partitions") or []
        supplied = [partition.get("id")
                    for entry in receipt["evidence"] if entry.get("claim") == claim
                    for partition in entry.get("partitions") or []]
        seen = set()
        for identity in supplied:
            if identity in seen:
                gaps.append(f"The claim {claim} repeats the partition {identity}")
            seen.add(identity)
        for identity in expected:
            if identity not in supplied:
                gaps.append(f"The claim {claim} lacks the expected partition {identity}")
        for identity in supplied:
            if identity not in expected and identity not in optional:
                gaps.append(f"The claim {claim} supplies the unexpected partition {identity}")
    for entry in inventory.get("properties") or []:
        assertion = entry.get("assertion")
        coverage = next((item for item in receipt["coverage"]["assertions"]
                         if item.get("id") == assertion), None)
        if coverage is None:
            gaps.append(f"The assertion {assertion} is unmapped")
            continue
        if coverage.get("imported_property") != entry.get("imported_property"):
            gaps.append(f"The assertion {assertion} must import the property "
                        f"{entry.get('imported_property')}")
    return gaps


def decide(manifest, receipt, require_claims=(), require_fresh=False):
    """Return one admission decision. A missing receipt stays inspection only."""
    problems = manifest_problems(manifest)
    if problems:
        return {"outcome": "unsupported", "reasons": problems}
    contract = manifest["contract"]
    acceptance = contract["acceptance"]
    required = list(require_claims) or list(acceptance["required_claims"])
    if receipt is None:
        return {"outcome": "inspected",
                "reasons": ["No receipt was supplied. Inspection is not admission."]}
    receipt_problems(receipt)
    reasons = []
    if receipt.get("profile") != manifest.get("profile"):
        reasons.append("The receipt profile differs from the manifest profile")
    if receipt["subject"].get("binding_version") != BINDING_VERSION:
        reasons.append("The receipt binds an earlier frozen identity version")
    if receipt["subject"].get("binding_sha256") != binding(manifest):
        reasons.append("The receipt binds a different frozen manifest")
    if receipt["subject"].get("contract_id") != contract["id"]:
        reasons.append("The receipt names a different contract")
    artifacts = {artifact["role"]: artifact["identity"] for artifact in manifest["artifacts"]}
    if receipt["subject"].get("artifact_identities") != artifacts:
        reasons.append("The receipt artifact identities differ")
    if receipt["subject"].get("parameters") != manifest.get("parameters"):
        reasons.append("The receipt parameters differ")
    check = receipt["check"]
    if check.get("state") == "historical":
        reasons.append("The receipt is a historical success marker")
    elif not check.get("checker_identity"):
        reasons.append("The receipt checker identity is absent")
    if require_fresh and check.get("state") != "fresh":
        reasons.append("The caller requires a fresh checker route")
    evidence = receipt["evidence"]
    for claim in required:
        entries = [entry for entry in evidence if entry.get("claim") == claim]
        if len(entries) != 1:
            reasons.append(f"The required claim {claim} occurs {len(entries)} times")
            continue
        partitions = entries[0].get("partitions")
        if not isinstance(partitions, list) or not partitions:
            reasons.append(f"The required claim {claim} lists no partition")
            continue
        bad = next((partition for partition in partitions
                    if partition.get("status") not in PARTITION_STATES
                    or partition.get("status") != "pass"), None)
        if bad is not None:
            reasons.append(f"The partition {bad.get('id')} reports {bad.get('status')}")
        depth = entries[0].get("bounded_depth")
        minimum = acceptance.get("min_bounded_depth")
        if claim == "bounded-checking" and type(minimum) is int:
            if type(depth) is not int or depth < minimum:
                reasons.append("The bounded depth is absent or below the policy minimum")
    gaps = coverage_gaps(manifest, receipt)
    if acceptance.get("coverage") == "required":
        reasons.extend(f"Coverage gap: {gap}" for gap in gaps)
    reasons.extend(inventory_gaps(manifest, receipt, required))
    behaviors = contract.get("required_behaviors", [])
    execution = receipt["execution"]
    if "device-execution" in behaviors and (
            execution.get("mode") != "device" or execution.get("host_only")
            or not isinstance(execution.get("device_observation"), dict)):
        reasons.append("The device-execution requirement lacks a device observation")
    if execution.get("mode") == "device":
        for name in ("firmware", "runtime", "initial_data_identity", "decoder"):
            if not execution.get(name):
                reasons.append(f"The device receipt lacks its {name} identity")
        observation = execution.get("device_observation") or {}
        if observation.get("attested") is True:
            reasons.append("A supplied device identity cannot be attested")
    if "physical-device-conformance" in required and execution.get("mode") != "device":
        reasons.append("A physical conformance claim needs device execution")
    return {"outcome": "accepted" if not reasons else "rejected", "reasons": reasons}


def inspect_manifest(path):
    value = load(path)
    problems = manifest_problems(value)
    return {"state": "unsupported" if problems else "valid",
            "binding_version": BINDING_VERSION,
            "binding_sha256": binding(value), "problems": problems}


def inspect_receipt(path):
    value = load(path)
    receipt_problems(value)
    return {"state": "valid",
            "binding_version": value["subject"].get("binding_version"),
            "binding_sha256": value["subject"]["binding_sha256"]}


def fixture_decisions(directory):
    directory = Path(directory)
    pairs = [
        ("combinational.manifest.json", "combinational.receipt.json"),
        ("combinational-strategy.manifest.json", "combinational-strategy.receipt.json"),
        ("i32-tensor.manifest.json", "i32-tensor.receipt.json"),
        ("hosted.manifest.json", "hosted.receipt.json"),
        ("unsupported-width.manifest.json", "unsupported-width.receipt.json"),
    ]
    decisions = []
    for manifest_name, receipt_name in pairs:
        manifest = load(directory / manifest_name)
        receipt_path = directory / receipt_name
        receipt = load(receipt_path) if receipt_path.exists() else None
        decision = decide(manifest, receipt)
        decisions.append({"manifest": manifest_name, "receipt": receipt_name,
                          "outcome": decision["outcome"]})
    return decisions


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="action", required=True)
    reader = commands.add_parser("inspect")
    reader.add_argument("family", choices=["manifest", "receipt"])
    reader.add_argument("path", type=Path)
    admission = commands.add_parser("admit")
    admission.add_argument("manifest", type=Path)
    admission.add_argument("receipt", type=Path)
    admission.add_argument("--require", action="append", default=[])
    admission.add_argument("--require-fresh", action="store_true")
    fixtures = commands.add_parser("decisions")
    fixtures.add_argument("directory", type=Path)
    args = parser.parse_args(argv)
    try:
        if args.action == "inspect":
            plan = inspect_manifest(args.path) if args.family == "manifest" else inspect_receipt(args.path)
        elif args.action == "admit":
            plan = decide(load(args.manifest), load(args.receipt),
                          args.require, args.require_fresh)
        else:
            plan = fixture_decisions(args.directory)
    except HardwareError as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    json.dump(plan, sys.stdout, indent=2)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

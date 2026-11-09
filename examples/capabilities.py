#!/usr/bin/env python3
"""Choose supported compiler-lab work from the capability matrix.

This consumer reads only the published JSON boundary.
It does not import compiler-lab internals.
It keeps three facts apart.
Compiled support says that dispatch code selects an operation.
Host presence says that a program exists on this machine.
Evidence says whether a real run passed.
"""

import argparse
import json
from pathlib import Path
import sys


SCHEMA = 1
OPERATIONS = ("campaign_execution", "replay_execution", "reduction", "benchmark")
HOST_STATES = ("present", "absent", "not_probed")


class CapabilityError(ValueError):
    """The published capability matrix does not satisfy its contract."""


def require(condition, message):
    if not condition:
        raise CapabilityError(message)


def load(path):
    try:
        with Path(path).open(encoding="utf-8") as stream:
            return json.load(stream)
    except (OSError, ValueError) as error:
        raise CapabilityError(f"Cannot read capabilities at {path}: {error}") from error


def check_unique(entries, family):
    seen = set()
    for entry in entries:
        require(isinstance(entry, dict), f"A {family} entry is not an object")
        identity = entry.get("id")
        require(isinstance(identity, str) and identity, f"A {family} identity is absent")
        require(identity not in seen, f"The {family} identity {identity} repeats")
        seen.add(identity)
    return seen


def matrix(value):
    """Validate one published matrix and return its entries by identity."""
    require(isinstance(value, dict), "The capability matrix must be an object")
    require(type(value.get("schema")) is int and value["schema"] == SCHEMA,
            f"Unsupported capability schema: {value.get('schema')!r}")
    require(isinstance(value.get("scope"), str) and value["scope"],
            "The capability scope is absent")
    tools = value.get("tool_dependencies")
    backends = value.get("backends")
    profiles = value.get("profiles")
    require(isinstance(tools, list) and tools, "The tool dependencies are absent")
    require(isinstance(backends, list) and backends, "The backends are absent")
    require(isinstance(profiles, list) and profiles, "The profiles are absent")
    tool_ids = check_unique(tools, "tool")
    backend_ids = check_unique(backends, "backend")
    profile_ids = check_unique(profiles, "profile")
    for tool in tools:
        host = tool.get("host")
        require(isinstance(host, dict), f"The host fact for {tool['id']} is absent")
        require(host.get("state") in HOST_STATES, f"The host state of {tool['id']} is unknown")
        require(host.get("exercised") is False,
                f"The host fact for {tool['id']} claims a tool run")
        require(isinstance(tool.get("shared"), bool), f"The shared flag of {tool['id']} is absent")
    for backend in backends:
        operations = backend.get("operations")
        require(isinstance(operations, list) and operations,
                f"The operations of {backend['id']} are absent")
        names = [entry.get("operation") for entry in operations]
        require(names == list(OPERATIONS), f"{backend['id']} has an unknown operation set")
        evidence = backend.get("evidence")
        require(isinstance(evidence, dict) and evidence.get("state") == "unverified",
                f"{backend['id']} claims verified evidence")
        for entry in operations:
            require(entry.get("state") in ("supported", "unsupported"),
                    f"{backend['id']} has an unknown operation state")
            require(isinstance(entry.get("reason"), str) and entry["reason"],
                    f"{backend['id']} lacks an operation reason")
        for tool in backend.get("tools", []):
            require(tool in tool_ids, f"{backend['id']} names an undeclared tool")
    for profile in profiles:
        evidence = profile.get("evidence")
        require(isinstance(evidence, dict) and evidence.get("state") == "unverified",
                f"The profile {profile['id']} claims verified evidence")
        for tool in profile.get("tools", []):
            require(tool in tool_ids, f"The profile {profile['id']} names an undeclared tool")
    return {
        "tools": {tool["id"]: tool for tool in tools},
        "backends": {backend["id"]: backend for backend in backends},
        "profiles": {profile["id"]: profile for profile in profiles},
    }


def host_plan(index, tools):
    """Return the absent shared tools that block a run on this host."""
    absent = []
    for identity in tools:
        host = index["tools"][identity]["host"]
        if host["state"] == "absent":
            absent.append((identity, host["detail"]))
    return absent


def select_backend(index, backend, operation):
    """Return one plan entry with an explicit state and reason."""
    require(backend in index["backends"], f"The backend {backend} is absent")
    require(operation in OPERATIONS, f"The operation {operation} is unknown")
    entry = index["backends"][backend]
    operation_entry = next(item for item in entry["operations"] if item["operation"] == operation)
    if operation_entry["state"] != "supported":
        return {
            "subject": backend,
            "operation": operation,
            "state": "unsupported",
            "reason": operation_entry["reason"],
        }
    absent = host_plan(index, entry["tools"])
    if absent:
        identity, detail = absent[0]
        return {
            "subject": backend,
            "operation": operation,
            "state": "unavailable",
            "reason": f"The compiled support exists. The host tool {identity} is absent: {detail}",
        }
    return {
        "subject": backend,
        "operation": operation,
        "state": "available",
        "reason": "The dispatch code selects this operation and each required tool exists.",
        "evidence": entry["evidence"]["detail"],
    }


def select_profile(index, profile):
    """Return one profile plan entry with an explicit state and reason."""
    require(profile in index["profiles"], f"The profile {profile} is absent")
    entry = index["profiles"][profile]
    absent = host_plan(index, entry["tools"])
    if absent:
        identity, detail = absent[0]
        return {
            "subject": profile,
            "operation": "profile",
            "state": "unavailable",
            "reason": f"The profile exists. The host tool {identity} is absent: {detail}",
        }
    return {
        "subject": profile,
        "operation": "profile",
        "state": "available",
        "reason": "The validation dispatch names this profile and each declared tool exists.",
        "evidence": entry["evidence"]["detail"],
    }


def choose(index, operation, prefer=()):
    """Choose one available backend and report every rejected candidate."""
    require(operation in OPERATIONS, f"The operation {operation} is unknown")
    order = [name for name in prefer if name in index["backends"]]
    order.extend(name for name in sorted(index["backends"]) if name not in order)
    rejected = []
    for backend in order:
        plan = select_backend(index, backend, operation)
        if plan["state"] == "available":
            return {"chosen": plan, "rejected": rejected}
        rejected.append(plan)
    return {"chosen": None, "rejected": rejected}


def summarize(index, operation):
    """Count the plan states for one operation across every backend."""
    counts = {"available": 0, "unavailable": 0, "unsupported": 0}
    for backend in sorted(index["backends"]):
        plan = select_backend(index, backend, operation)
        counts[plan["state"]] += 1
    return counts


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("matrix", help="A capabilities.json written by compiler-lab")
    parser.add_argument("--operation", choices=OPERATIONS, default="campaign_execution")
    parser.add_argument("--backend")
    parser.add_argument("--profile")
    parser.add_argument("--choose", action="store_true")
    options = parser.parse_args(argv)
    try:
        index = matrix(load(options.matrix))
        if options.profile:
            plan = select_profile(index, options.profile)
        elif options.backend:
            plan = select_backend(index, options.backend, options.operation)
        elif options.choose:
            plan = choose(index, options.operation)
        else:
            plan = {
                "operation": options.operation,
                "states": summarize(index, options.operation),
                "detail": "Supply --backend, --profile, or --choose for one decision.",
            }
    except CapabilityError as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    json.dump(plan, sys.stdout, indent=2)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

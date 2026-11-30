"""Replay trusted, digest-pinned Noble quality evidence without running search."""

import argparse
import hashlib
import json
from pathlib import Path
import re

STRATEGIES = {"greedy", "inferred"}
BUDGET = {"rounds": 4, "variants": 32, "seconds": 5, "smt_ms": 1000}
TARGET = "x86_64-unknown-linux-gnu"
MEASUREMENT = {"protocol": "optimization-pilot-kernel-batch-v1", "clock": "CLOCK_MONOTONIC_RAW",
               "warmups": 3, "samples": 15, "repetitions": 4096}
KIND = "compiler-lab-noble-held-out-quality/v1"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def pinned(root, ref):
    path = (root / ref["path"]).resolve()
    require(path.is_relative_to(root), f"Artifact outside evidence root: {ref['path']}")
    data = path.read_bytes()
    require(sha(data) == ref["sha256"], f"Changed digest: {ref['path']}")
    return data


def freeze(root, contract):
    # r[noble_quality.frozen_graphs]
    require(contract["kind"] == KIND, "Unsupported comparison identity")
    train, held = contract["training"], contract["holdout"]
    require(train and held and not (train.keys() & held.keys()), "Invalid graph ID split")
    for row in (*train.values(), *held.values()):
        require(isinstance(row["family"], str) and row["family"], "Missing family ID")
    require(not ({r['family'] for r in train.values()} & {r['family'] for r in held.values()}),
            "Training/holdout family overlap")
    require(not ({r['graph']['sha256'] for r in train.values()} &
                 {r['graph']['sha256'] for r in held.values()}), "Training/holdout graph overlap")
    for row in (*train.values(), *held.values()):
        pinned(root, row["graph"])
    require(contract["budget"] == BUDGET, "Changed search budget")
    require(contract["target"] == TARGET and contract["measurement"] == MEASUREMENT,
            "Unsupported target or measurement protocol")
    require(set(contract["strategies"]) == STRATEGIES, "Expected greedy and inferred strategies")
    for strategy in contract["strategies"].values():
        require(strategy["revision"] and strategy["budget"] == BUDGET, "Unequal strategy limits")
        pinned(root, strategy["rules"])
    require(set(contract["tools"]) == {"alive-tv", "opt", "llc", "clang", "compiler-lab"},
            "Incomplete tool pins")
    require(contract["source"], "Missing Noble source closure")
    for ref in [*contract["source"], *contract["tools"].values(), contract["workload"], contract["build"]]:
        pinned(root, ref)


def relations(original, module, art):
    graph, candidate, cert, optimized, obj = (
        art[k] for k in ("graph", "module", "certificate", "optimized", "object"))
    return {
        "graph-rewrite": ("semantic-validation", [original, graph, cert]),
        "original-lowering": ("semantic-validation", [original, module]),
        "candidate-lowering": ("semantic-validation", [graph, candidate]),
        "llvm-forward": ("semantic-validation", [module, candidate]),
        "llvm-reverse": ("semantic-validation", [candidate, module]),
        "llvm-optimisation": ("semantic-validation", [candidate, optimized]),
        "native-artifact": ("concrete-agreement", [optimized, obj]),
    }

def replay_fold(original, candidate, certificate):
    """Check the exact text edit for each admitted wrapping constant fold."""
    lines = original.decode().splitlines(keepends=True)
    nodes = {}
    for index, line in enumerate(lines):
        match = re.fullmatch(r"%(\d+) = (.+)\n", line)
        if match:
            node = int(match[1])
            if node in nodes:
                return False
            nodes[node] = index
    mask = (1 << 64) - 1
    try:
        for step in certificate["steps"]:
            node, (left, right) = step["node"], step["operands"]
            if not (0 <= left < node and 0 <= right < node):
                return False
            index = nodes[node]
            if lines[index] != f"%{node} = i64.add %{left} %{right}\n":
                return False
            values = []
            for operand in (left, right):
                match = re.fullmatch(rf"%{operand} = const i64 (-?\d+)\n", lines[nodes[operand]])
                if not match:
                    return False
                value = int(match[1])
                if not -(1 << 63) <= value < 1 << 63:
                    return False
                values.append(value & mask)
            total = sum(values) & mask
            if [step[k] for k in ("first_bits", "second_bits", "claimed")] != [
                    f"0x{value:016x}" for value in (*values, total)]:
                return False
            signed = total if total < 1 << 63 else total - (1 << 64)
            lines[index] = f"%{node} = const i64 {signed}\n"
    except (ValueError, KeyError, TypeError):
        return False
    return "".join(lines).encode() == candidate



def side(root, contract, original, source, name, row):
    graph = sha(original)
    expected = {"input": graph, "budget": BUDGET, "strategy": contract["strategies"][name],
                "target": TARGET, "tools": contract["tools"], "build": contract["build"],
                "workload": contract["workload"], "measurement": MEASUREMENT}
    require(row["terms"] == expected, f"{name}: changed comparison terms")
    result = {"search": row["search"], "checks": row.get("checks", {}), "missing": []}
    status = row["search"]["status"]
    require(status in {"candidate", "rejected", "timeout", "unsupported", "not-run"},
            f"{name}: invalid search status")
    if status != "candidate":
        result["missing"].append(status)
        return result
    artifacts = {}
    for key in ("graph", "module", "certificate", "optimized", "object"):
        ref = row.get("artifacts", {}).get(key)
        if ref is None:
            result["missing"].append(key)
            artifacts[key] = None
        else:
            pinned(root, ref)
            artifacts[key] = ref["sha256"]
    result["artifacts"] = artifacts
    if artifacts["certificate"] is not None:
        certificate = json.loads(pinned(root, row["artifacts"]["certificate"]))
        if (certificate.get("schema") != "ngraph-certificate-pair/v1" or
                certificate.get("revision") != "ngraph-cert/0" or
                not isinstance(certificate.get("steps"), list) or
                any(step.get("rule") != "fold-add-constants" for step in certificate["steps"])):
            result["missing"].append("unsupported-certificate-profile")
        elif artifacts["graph"] is not None and not replay_fold(
                original, pinned(root, row["artifacts"]["graph"]), certificate):
            result["missing"].append("certificate-replay-failed")
    for key, (status, endpoints) in relations(graph, source, artifacts).items():
        check = result["checks"].get(key, {})
        if (None in endpoints or check.get("status") != status or
                check.get("endpoints") != endpoints or not check.get("receipt")):
            result["missing"].append(key)
        else:
            receipt = json.loads(pinned(root, check["receipt"]))
            claim = {"relation": key, "status": status, "endpoints": endpoints,
                     "terms": expected}
            if key == "native-artifact":
                claim.update(machine_code=row.get("machine_code"), timing=row.get("timing"))
            if receipt != claim:
                result["missing"].append(key)
    if result["missing"]:
        return result

    # Read code only after the object and its native observation are eligible.
    code = row.get("machine_code", {})
    text = code.get("hex", "")
    if (code.get("object_sha256") != artifacts["object"] or
            code.get("format") != "elf-x86_64-relocatable" or code.get("symbol") != "noble_i64" or
            type(code.get("relocations")) is not int or code["relocations"] != 0 or
            not re.fullmatch(r"(?:[0-9a-f]{2})+", text) or
            code.get("bytes") != len(text) // 2 or code.get("sha256") != sha(bytes.fromhex(text))):
        result["missing"].append("supported-machine-code")
        return result
    result["machine_code"] = code
    result["timing"] = row.get("timing")
    return result


def decision(sides, workload):
    # r[noble_quality.checked_code]
    greedy, inferred = (sides[k] for k in ("greedy", "inferred"))
    if greedy["missing"] or inferred["missing"]:
        return "ineligible"
    if greedy["machine_code"]["hex"] == inferred["machine_code"]["hex"]:
        return "identical-code"
    timings = []
    for row in (greedy, inferred):
        t = row.get("timing") or {}
        samples = t.get("samples_ns")
        if (not isinstance(t.get("host"), str) or not t["host"].strip() or
                t.get("workload_sha256") != workload or t.get("measurement") != MEASUREMENT or
                t.get("object_sha256") != row["artifacts"]["object"] or
                not isinstance(samples, list) or len(samples) != MEASUREMENT["samples"] or
                any(type(s) is not int or s <= 0 for s in samples)):
            return "unresolved-timing"
        timings.append(t)
    g, i = timings
    if g["host"] != i["host"]:
        return "unresolved-timing"
    gs, ns = g["samples_ns"], i["samples_ns"]
    if max(ns) < min(gs):
        return "inferred-faster"
    if max(gs) < min(ns):
        return "greedy-faster"
    return "overlapping-timings"


def replay(root, contract_ref, evidence_ref=None):
    root = root.resolve()
    contract = json.loads(pinned(root, contract_ref))
    freeze(root, contract)
    report = {"contract": contract_ref["sha256"], "graphs": []}
    if evidence_ref is None:
        return {**report, "status": "proofs-unavailable"}
    evidence = json.loads(pinned(root, evidence_ref))
    require(evidence["contract"] == contract_ref["sha256"], "Changed comparison contract")
    require(evidence["graphs"].keys() == contract["holdout"].keys(), "Changed held-out inventory")
    for graph_id, graph in sorted(contract["holdout"].items()):
        row = evidence["graphs"][graph_id]
        require(set(row["strategies"]) == STRATEGIES, f"{graph_id}: missing strategy")
        source = sha(pinned(root, row["original_module"]))
        original = pinned(root, graph["graph"])
        sides = {name: side(root, contract, original, source, name, proposal)
                 for name, proposal in sorted(row["strategies"].items())}
        report["graphs"].append({"id": graph_id, "strategies": sides,
                                 "decision": decision(sides, contract["workload"]["sha256"])})
    return {**report, "status": "replayed", "evidence": evidence_ref["sha256"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path)
    parser.add_argument("--contract")
    parser.add_argument("--contract-sha256")
    parser.add_argument("--evidence")
    parser.add_argument("--evidence-sha256")
    args = parser.parse_args()
    if not any(vars(args).values()):
        report = json.loads(Path(__file__).with_name("availability.json").read_bytes())
    else:
        if (not all((args.root, args.contract, args.contract_sha256)) or
                bool(args.evidence) != bool(args.evidence_sha256)):
            parser.error("Supply the evidence root and both fields for each pin")
        try:
            report = replay(args.root, {"path": args.contract, "sha256": args.contract_sha256},
                            {"path": args.evidence, "sha256": args.evidence_sha256}
                            if args.evidence else None)
        except FileNotFoundError as error:
            report = {"status": "artifact-unavailable", "detail": str(error)}
        except (ValueError, KeyError, TypeError, AttributeError, OSError) as error:
            report = {"status": "refused", "detail": str(error)}
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["status"] == "replayed" else 1


if __name__ == "__main__":
    raise SystemExit(main())

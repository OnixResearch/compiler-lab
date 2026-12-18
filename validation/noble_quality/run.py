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
FOLD_REVISION = "ngraph-cert/0"
ALGEBRA_REVISION = "ngraph-cert/3"
FOLD_RULE = "fold-add-constants"
XOR_RULE = "cancel-shared-xor"
OPERAND_OPS = {"i64.add", "i64.sub", "i64.mul", "i64.xor"}
ZERO_BITS = "0x0000000000000000"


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


def node_reference(text):
    match = re.fullmatch(r"%(\d+)", text)
    return int(match[1]) if match else None


def operands(words):
    if words and words[0] in OPERAND_OPS and len(words) == 3:
        left, right = node_reference(words[1]), node_reference(words[2])
        if left is not None and right is not None:
            return left, right
    return None


def replay_algebra(original, candidate, certificate):
    """Replay fold and shared-XOR cancellation steps without replacing the XOR node."""
    lines = original.decode().splitlines(keepends=True)
    body, order = {}, []
    first = output = None
    for index, line in enumerate(lines):
        match = re.fullmatch(r"%(\d+) = (.+)\n", line)
        if match:
            node = int(match[1])
            if node in body or (order and node != order[-1] + 1):
                return False
            body[node] = match[2].split(" ")
            order.append(node)
            if first is None:
                first = index
        elif line.startswith("out "):
            if output is not None:
                return False
            match = re.fullmatch(r"out %(\d+)\n", line)
            if not match:
                return False
            output = int(match[1])
        elif first is not None:
            return False
    if first is None or output is None or output not in body:
        return False
    if lines[-1] != lines[index] or not lines[-1].startswith("out "):
        return False

    mask = (1 << 64) - 1
    rewrites = {}
    try:
        for step in certificate["steps"]:
            rule, node = step["rule"], step["node"]
            pair = step["operands"]
            if type(node) is not int or node not in body or not isinstance(pair, list) or len(pair) != 2:
                return False
            left, right = pair
            if type(left) is not int or type(right) is not int:
                return False
            if not (0 <= left < node and 0 <= right < node):
                return False
            if rule == FOLD_RULE:
                if body[node] != ["i64.add", f"%{left}", f"%{right}"]:
                    return False
                values = []
                for operand in (left, right):
                    words = body[operand]
                    if len(words) != 3 or words[0] != "const" or words[1] != "i64":
                        return False
                    value = int(words[2])
                    if not -(1 << 63) <= value < 1 << 63:
                        return False
                    values.append(value & mask)
                total = sum(values) & mask
                if [step.get(key) for key in ("first_bits", "second_bits", "claimed")] != [
                        f"0x{value:016x}" for value in (*values, total)]:
                    return False
                body[node] = ["const", "i64",
                              str(total if total < 1 << 63 else total - (1 << 64))]
            elif rule == XOR_RULE:
                aux = step.get("aux")
                if type(aux) is not int or not (0 <= aux < node):
                    return False
                if body[node] != ["i64.xor", f"%{left}", f"%{right}"]:
                    return False
                if body[right] != ["i64.xor", f"%{aux}", f"%{left}"]:
                    return False
                if any(step.get(key, ZERO_BITS) != ZERO_BITS
                       for key in ("first_bits", "second_bits", "claimed")):
                    return False
                rewrites[node] = aux
            else:
                return False
    except (ValueError, KeyError, TypeError):
        return False

    def resolve(node):
        seen = set()
        while node in rewrites:
            if node in seen:
                return None
            seen.add(node)
            node = rewrites[node]
        return node

    for node in order:
        pair = operands(body[node])
        if node in rewrites or pair is None:
            continue
        left, right = resolve(pair[0]), resolve(pair[1])
        if left is None or right is None or left not in body or right not in body:
            return False
        body[node] = [body[node][0], f"%{left}", f"%{right}"]
    output = resolve(output)
    if output is None:
        return False

    if certificate.get("prune", False):
        live, work = set(), [output]
        work.extend(node for node in order if body[node][0] == "input")
        while work:
            node = work.pop()
            if node in live or node not in body:
                continue
            live.add(node)
            pair = operands(body[node])
            if pair is not None:
                work.extend(pair)
        mapping = {node: new for new, node in enumerate(n for n in order if n in live)}
        if output not in mapping:
            return False
        for node in mapping:
            pair = operands(body[node])
            if pair is not None and (pair[0] not in mapping or pair[1] not in mapping):
                return False
        body = {mapping[node]: (body[node] if operands(body[node]) is None else [
            body[node][0], f"%{mapping[operands(body[node])[0]]}",
            f"%{mapping[operands(body[node])[1]]}"]) for node in mapping}
        order = [node for node in order if node in live]
        order = [mapping[node] for node in order]
        output = mapping[output]
    rendered = "".join(lines[:first])
    rendered += "".join(f"%{node} = {' '.join(body[node])}\n" for node in order)
    rendered += f"out %{output}\n"
    return rendered.encode() == candidate


def certificate_profile(certificate, original, candidate):
    """Return the refusal for an unsupported profile, or None after the replay."""
    if not isinstance(certificate.get("steps"), list):
        return "unsupported-certificate-profile"
    revision, steps = certificate.get("revision"), certificate["steps"]
    if revision == FOLD_REVISION:
        if any(step.get("rule") != FOLD_RULE for step in steps):
            return "unsupported-certificate-profile"
        return None if replay_fold(original, candidate, certificate) else "certificate-replay-failed"
    if revision == ALGEBRA_REVISION:
        if any(step.get("rule") not in {FOLD_RULE, XOR_RULE} for step in steps):
            return "unsupported-certificate-profile"
        return None if replay_algebra(original, candidate, certificate) else "certificate-replay-failed"
    return "unsupported-certificate-profile"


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
        if certificate.get("schema") != "ngraph-certificate-pair/v1":
            result["missing"].append("unsupported-certificate-profile")
        elif artifacts["graph"] is not None:
            refusal = certificate_profile(
                certificate, original, pinned(root, row["artifacts"]["graph"]))
            if refusal is not None:
                result["missing"].append(refusal)
        else:
            refusal = certificate_profile(certificate, original, b"")
            if refusal == "unsupported-certificate-profile":
                result["missing"].append(refusal)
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

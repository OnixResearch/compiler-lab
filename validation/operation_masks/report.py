"""Summarize a predeclared full-mask and subset experiment.

Use: python3 validation/operation_masks/report.py plan.json arms.json

Both inputs use schema 1. The plan gives budget_ns, controls, and ordered pairs.
Each pair gives pair_id, campaign_seed, and a seeded subset_mask record.
The arms input gives arms in start order. Each arm gives the pair_id, arm
(full or subset), campaign_seed, mask, controls, budget_ns, setup_ns, elapsed_ns,
stop_reason, and attempts. Use the full mask with no seed for the full arm.

Controls describe the instrumented binary BLAKE3, machine identity, backend
options, cache policy, resource limits, generator, case size, and metric.
Start each arm clock before setup. Use stop_reason deadline at the cutoff.
Run the arms in full/subset order for the first pair. Reverse each next pair.

Each attempt gives index, seed, start_ns, end_ns, outcome, region_entries, and
replayed_failure_signatures. Use nanoseconds relative to the arm clock. Use
[package-relative path, line, column] for each covered LLVM compiler region
entry. Report one event per attempted case, including the final in-flight case.
Use pass or failure for a complete result, timeout for a timed-out attempt,
and incomplete for an attempt aborted at the deadline. Complete any replay
before end_ns. Charge all attempts, but count only results strictly before
the cutoff. Do not use generated operation counts as coverage evidence.
"""

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

U64_MAX = (1 << 64) - 1
METRIC = "compiler-region"
GENERATOR = "scalar-v2"
ARM_KINDS = ("full", "subset")
OUTCOMES = ("pass", "failure", "timeout", "incomplete")
CATALOGUE = tuple("""
    add and byte_swap leading_zeros mul or pop_count rotate_left shl shr
    signed_div signed_max signed_min signed_rem signed_shr sub trailing_zeros
    unsigned_div unsigned_max unsigned_min unsigned_rem xor
""".split())
CONTROL_KEYS = (
    "instrumented_binary_blake3", "machine", "backend_options", "cache_policy",
    "resource_limits", "generator", "case_size", "metric",
)


def uint(value, minimum=0):
    return type(value) is int and minimum <= value <= U64_MAX


def text(value):
    return isinstance(value, str) and bool(value.strip())


def mask_record(names, seed=None):
    data = "operation-mask-v1\n" + "".join(f"{name}\n" for name in names)
    record = {"policy_version": 1, "operations": list(names),
              "digest": hashlib.sha256(data.encode("ascii")).hexdigest()}
    if seed is not None:
        record["mask_seed"] = seed
    return record


def same_json(left, right):
    return json.dumps(left, sort_keys=True) == json.dumps(right, sort_keys=True)


def is_subset_mask(mask):
    if not isinstance(mask, dict):
        return False
    ops, seed = mask.get("operations"), mask.get("mask_seed")
    return (isinstance(ops, list) and 0 < len(ops) < len(CATALOGUE)
            and all(op in CATALOGUE for op in ops) and ops == sorted(set(ops))
            and uint(seed) and same_json(mask, mask_record(ops, seed)))


def valid_controls(controls):
    if not isinstance(controls, dict) or any(key not in controls for key in CONTROL_KEYS):
        return False
    binary = controls["instrumented_binary_blake3"]
    return (isinstance(binary, str) and re.fullmatch(r"[0-9a-f]{64}", binary) is not None
            and text(controls["machine"]) and text(controls["cache_policy"])
            and isinstance(controls["backend_options"], dict)
            and isinstance(controls["resource_limits"], dict) and bool(controls["resource_limits"])
            and controls["generator"] == GENERATOR and controls["metric"] == METRIC
            and uint(controls["case_size"], 1))


def read_envelope(data, field):
    if (not isinstance(data, dict) or not same_json(data.get("schema"), 1)
            or not isinstance(data.get(field), list)):
        raise ValueError(f"Expected schema 1 with a {field} array")
    return data[field]


def valid_region(region):
    return (isinstance(region, list) and len(region) == 3 and text(region[0])
            and uint(region[1], 1) and uint(region[2], 1))


def summarize_arm(arm, campaign_seed):
    budget, setup, elapsed = (arm.get(key) for key in ("budget_ns", "setup_ns", "elapsed_ns"))
    attempts = arm.get("attempts")
    if not (uint(budget, 1) and uint(setup) and uint(elapsed) and setup <= elapsed
            and isinstance(attempts, list)):
        return None, ["invalid arm clock or missing attempts"]
    errors = []
    if arm.get("stop_reason") != "deadline" or elapsed < budget:
        errors.append("arm did not reach its deadline")
    regions, signatures = set(), set()
    complete = timeouts = 0
    last_end = setup
    for index, attempt in enumerate(attempts):
        if not isinstance(attempt, dict):
            return None, [*errors, f"invalid attempt {index}"]
        start, end = (attempt.get(key) for key in ("start_ns", "end_ns"))
        outcome = attempt.get("outcome")
        entries = attempt.get("region_entries")
        replayed = attempt.get("replayed_failure_signatures")
        if not (uint(start) and uint(end) and last_end <= start <= end <= elapsed
                and outcome in OUTCOMES and isinstance(entries, list)
                and all(valid_region(entry) for entry in entries)
                and isinstance(replayed, list) and all(map(text, replayed))):
            return None, [*errors, f"invalid attempt {index}"]
        if (not uint(attempt.get("index")) or attempt["index"] != index
                or not uint(attempt.get("seed"))
                or attempt["seed"] != ((campaign_seed + index) & U64_MAX)):
            errors.append(f"attempt {index} does not match the declared seed sequence")
        if start >= budget:
            errors.append(f"attempt {index} starts at or after the deadline")
        if outcome == "incomplete" and (end < budget or index + 1 != len(attempts)):
            errors.append(f"attempt {index} stopped before the deadline or was not last")
        last_end = end
        timeouts += outcome == "timeout"
        if start < budget and end < budget and outcome in ("pass", "failure"):
            complete += 1
            regions.update(map(tuple, entries))
            signatures.update(replayed)
        if outcome != "failure" and replayed:
            errors.append(f"attempt {index} reports replayed failures without a failure outcome")
    return {
        "attempted_trials": len(attempts), "executed_trials": complete,
        "timeouts": timeouts, "elapsed_ns": elapsed, "setup_ns": setup,
        "distinct_regions": len(regions), "region_entries": sorted(regions),
        "distinct_replayed_failures": len(signatures),
        "replayed_failure_signatures": sorted(signatures),
    }, errors


def report(plan, record):
    specifications = read_envelope(plan, "pairs")
    arms = read_envelope(record, "arms")
    budget, controls = plan.get("budget_ns"), plan.get("controls")
    if not specifications or not uint(budget, 1) or not valid_controls(controls):
        raise ValueError("Expected planned pairs, a positive deadline, and experiment controls")
    full_mask = mask_record(CATALOGUE)
    grouped = {}
    for spec in specifications:
        if not (isinstance(spec, dict) and text(spec.get("pair_id"))
                and spec["pair_id"] not in grouped and uint(spec.get("campaign_seed"))
                and is_subset_mask(spec.get("subset_mask"))):
            raise ValueError("Each pair needs a unique ID, a campaign seed, and a seeded subset")
        grouped[spec["pair_id"]] = []
    unexpected = []
    positions = {spec["pair_id"]: index for index, spec in enumerate(specifications)}
    out_of_order = set()
    latest_pair = None
    for arm in arms:
        if (isinstance(arm, dict) and text(arm.get("pair_id"))
                and arm["pair_id"] in grouped and arm.get("arm") in ARM_KINDS):
            grouped[arm["pair_id"]].append(arm)
            pair_id = arm["pair_id"]
            if latest_pair is not None and positions[pair_id] < positions[latest_pair]:
                out_of_order.update((pair_id, latest_pair))
            else:
                latest_pair = pair_id
        else:
            unexpected.append(arm)

    results = []
    for position, spec in enumerate(specifications):
        pair_id, seed = spec["pair_id"], spec["campaign_seed"]
        order = ARM_KINDS if position % 2 == 0 else ARM_KINDS[::-1]
        observed = grouped[pair_id]
        reasons = []
        if pair_id in out_of_order:
            reasons.append("pair order differs from the declaration")
        if tuple(arm["arm"] for arm in observed) != order:
            reasons.append("arm order or arm count differs from the declaration")
        summaries = []
        for arm in observed:
            kind = arm["arm"]
            expected_mask = full_mask if kind == "full" else spec["subset_mask"]
            for key, expected in (("budget_ns", budget), ("controls", controls),
                                  ("campaign_seed", seed), ("mask", expected_mask)):
                if not same_json(arm.get(key), expected):
                    reasons.append(f"{kind}: {key} differs from the declaration")
            metrics, errors = summarize_arm(arm, seed)
            reasons.extend(f"{kind}: {error}" for error in errors)
            summaries.append({"evidence": arm, "metrics": metrics})
        differences = None
        if not reasons:
            by_kind = {arm["evidence"]["arm"]: arm["metrics"] for arm in summaries}
            differences = {
                key: by_kind["subset"][key] - by_kind["full"][key]
                for key in ("distinct_regions", "executed_trials", "elapsed_ns", "timeouts",
                            "distinct_replayed_failures")
            }
        results.append({"pair_id": pair_id, "eligible": not reasons,
                        "expected_order": order, "ineligible_reasons": reasons,
                        "arms": summaries, "subset_minus_full": differences})
    return {
        "schema": 1, "kind": "operation-mask-paired-cost", "plan": plan,
        "stopping_rule": "start clock before setup and count complete trials ending before the deadline",
        "planned_pairs": len(specifications), "recorded_arms": len(arms),
        "eligible_pairs": sum(pair["eligible"] for pair in results),
        "ineligible_pairs": sum(not pair["eligible"] for pair in results),
        "pairs": results, "unexpected_arms": unexpected,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    parser.add_argument("arms", type=Path)
    args = parser.parse_args()
    try:
        plan = json.loads(args.plan.read_text(encoding="utf-8"))
        arms = json.loads(args.arms.read_text(encoding="utf-8"))
        json.dump(report(plan, arms), sys.stdout, indent=2)
        print()
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()

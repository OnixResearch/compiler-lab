"""Validate authenticated supervisor records and summarize supervised batch latency.

The caller must authenticate the complete evidence against an independent owner
receipt before it calls summarize. The owner must keep the clock, counters, and
return validation outside candidate control. This module checks record consistency.
"""

import hashlib
import json
import math
import random
import re
from statistics import median


SCHEMA = "heldout-owner-timing-v1"
_POLICY_TEXT = ("clock", "clock_scope", "reset_policy", "load_policy", "frequency_policy")
_POLICY_POSITIVE = ("batch_repetitions", "timeout_ns", "bootstrap_resamples")
_POLICY_KEYS = set(_POLICY_TEXT + _POLICY_POSITIVE) | {
    "supervisor_sha256", "host_sha256", "pinned_cpu", "warmup_pairs", "timed_pairs", "bootstrap_seed",
}
_ROW_KEYS = {"case", "replicate", "case_sha256", "candidate_sha256", "baseline_sha256", "batch_inputs"}
_SAMPLE_KEYS = {
    "role", "start_ns", "end_ns", "dispatch_count", "completion_count",
    "validated_count", "correct", "abi_ok", "overhead_ns",
}
_ROLES = ("baseline", "candidate")


def _fields(value, keys):
    return isinstance(value, dict) and value.keys() == keys


def _integer(value, minimum=0):
    return type(value) is int and minimum <= value < 2**64


def _text(value):
    return isinstance(value, str) and bool(value.strip())


def _digest(value, alphabet="0-9a-f"):
    return isinstance(value, str) and re.fullmatch(f"[{alphabet}]{{64}}", value) is not None


def policy_digest(policy):
    data = json.dumps(policy, sort_keys=True, separators=(",", ":"),
                      ensure_ascii=True, allow_nan=False).encode()
    return hashlib.sha256(data).hexdigest()


def validate_policy(policy):
    """Raise ValueError if the locked timing policy is invalid."""
    if not _fields(policy, _POLICY_KEYS):
        raise ValueError("invalid timing policy fields")
    if not _digest(policy["supervisor_sha256"]) or not _digest(policy["host_sha256"], "0-9a-fA-F"):
        raise ValueError("invalid timing policy identity")
    if any(not _text(policy[key]) for key in _POLICY_TEXT):
        raise ValueError("invalid timing policy description")
    if (any(not _integer(policy[key], 1) for key in _POLICY_POSITIVE)
            or not _integer(policy["bootstrap_seed"])
            or not _integer(policy["pinned_cpu"])
            or type(policy["warmup_pairs"]) is not int or policy["warmup_pairs"] != 5
            or type(policy["timed_pairs"]) is not int or policy["timed_pairs"] != 30):
        raise ValueError("invalid timing policy counts")


def _schedule_row(row):
    return (_fields(row, _ROW_KEYS)
            and _text(row["case"])
            and _integer(row["replicate"])
            and _integer(row["batch_inputs"], 1)
            and all(_digest(row[key]) for key in ("case_sha256", "candidate_sha256", "baseline_sha256")))


def _sample(sample, expected_count, previous_end, timeout):
    if (not _fields(sample, _SAMPLE_KEYS)
            or sample["correct"] is not True or sample["abi_ok"] is not True
            or any(not _integer(sample[key]) or sample[key] != expected_count
                   for key in ("dispatch_count", "completion_count", "validated_count"))):
        raise ValueError("invalid owner completion or validation")
    start, end, overhead = sample["start_ns"], sample["end_ns"], sample["overhead_ns"]
    if (not all(_integer(value) for value in (start, end, overhead))
            or not previous_end < start < end or end - start > timeout or overhead > timeout):
        raise ValueError("invalid owner clock or overhead")
    return end, end - start


def _paired_rows(policy, evidence, schedule):
    if (not _fields(evidence, {"schema", "policy_sha256", "host_sha256", "rows"})
            or evidence["schema"] != SCHEMA):
        raise ValueError("invalid owner timing evidence schema")
    if evidence["host_sha256"] != policy["host_sha256"]:
        raise ValueError("owner timing host mismatch")
    if evidence["policy_sha256"] != policy_digest(policy):
        raise ValueError("owner timing policy mismatch")
    rows = evidence["rows"]
    if (not isinstance(schedule, list) or not schedule or not isinstance(rows, list)
            or len(rows) != len(schedule)):
        raise ValueError("incomplete owner timing schedule")

    seen = set()
    count, previous_end = 0, -1
    warmup = policy["warmup_pairs"]
    for expected, observed in zip(schedule, rows):
        if not _schedule_row(expected) or not _fields(observed, _ROW_KEYS | {"pairs"}):
            raise ValueError("invalid owner timing row fields")
        identity = {key: observed[key] for key in _ROW_KEYS}
        if not _schedule_row(identity) or identity != expected:
            raise ValueError("owner timing row identity mismatch")
        key = (identity["case"], identity["replicate"])
        if key in seen:
            raise ValueError("Repeated owner timing row")
        seen.add(key)
        pairs = observed["pairs"]
        if not isinstance(pairs, list) or len(pairs) != warmup + policy["timed_pairs"]:
            raise ValueError("incomplete owner timing pairs")

        timed, previous_first = [], None
        for index, pair in enumerate(pairs):
            if (not isinstance(pair, list) or len(pair) != 2
                    or not all(_fields(item, _SAMPLE_KEYS) for item in pair)):
                raise ValueError("incomplete owner timing pair")
            order = tuple(item["role"] for item in pair)
            if order not in (_ROLES, _ROLES[::-1]) or order[0] == previous_first:
                raise ValueError("invalid owner timing pair order")
            previous_first = order[0]
            durations, overhead = {}, {}
            for item, role in zip(pair, order):
                count += policy["batch_repetitions"] * identity["batch_inputs"]
                previous_end, durations[role] = _sample(item, count, previous_end, policy["timeout_ns"])
                overhead[role] = item["overhead_ns"]
            if index >= warmup:
                timed.append({
                    "order": list(order),
                    "baseline_ns": durations["baseline"],
                    "candidate_ns": durations["candidate"],
                    "overhead_ns": overhead,
                    "speedup": durations["baseline"] / durations["candidate"],
                })
        yield identity, timed


def _percentile(ordered, probability):
    index = (len(ordered) - 1) * probability
    lower = int(index)
    fraction = index - lower
    if not fraction:
        return ordered[lower]
    return ordered[lower] + fraction * (ordered[lower + 1] - ordered[lower])


def _quartiles(values):
    ordered = sorted(values)
    return {"q1": _percentile(ordered, 0.25), "median": median(ordered), "q3": _percentile(ordered, 0.75)}


def _bootstrap(groups, seed, resamples):
    rng = random.Random(seed)
    draws = []
    for _ in range(resamples):
        # Preserve each replicate's pair count for every selected case occurrence.
        selected = [groups[rng.randrange(len(groups))] for _ in groups]
        medians = (median(rng.choice(stratum) for stratum in case for _ in stratum) for case in selected)
        draws.append(math.exp(math.fsum(map(math.log, medians)) / len(groups)))
    draws.sort()
    return [_percentile(draws, 0.025), _percentile(draws, 0.975)]


def summarize(policy: dict, evidence: dict, schedule: list[dict]) -> dict:
    """Return statistics for one entrant position, or raise ValueError.

    Evidence rows copy the schedule in order. Pair arrays contain two owner
    samples in execution order. The first five pairs serve as warmup. Each
    count is cumulative from zero within the evidence stream. The supervisor
    increments it only for its own dispatch, return, or validation event.
    Report raw elapsed time without subtraction of boundary overhead.
    """
    validate_policy(policy)
    cases = {}
    for identity, timed in _paired_rows(policy, evidence, schedule):
        name = identity["case"]
        ratios = [pair["speedup"] for pair in timed]
        cases.setdefault(name, []).append((ratios, {
            **identity,
            "speedup": _quartiles(ratios),
            "pairs": timed,
        }))

    by_case = []
    groups = []
    for name, replicates in cases.items():
        strata = [ratios for ratios, _ in replicates]
        groups.append(strata)
        by_case.append({
            "case": name,
            "speedup": _quartiles(ratio for stratum in strata for ratio in stratum),
            "replicates": [report for _, report in replicates],
        })
    point = math.exp(math.fsum(math.log(case["speedup"]["median"]) for case in by_case) / len(by_case))
    low, high = _bootstrap(groups, policy["bootstrap_seed"], policy["bootstrap_resamples"])
    advantage = "candidate" if low > 1 else "baseline" if high < 1 else "unresolved"
    return {
        "metric": "supervised batch latency",
        "host_sha256": policy["host_sha256"],
        "clock": policy["clock"],
        "clock_scope": policy["clock_scope"],
        "pinned_cpu": policy["pinned_cpu"],
        "policy_sha256": evidence["policy_sha256"],
        "geomean_speedup": point,
        "ci95": [low, high],
        "advantage": advantage,
        "bootstrap": {
            "method": "percentile, resample cases then pairs within replicate",
            "seed": policy["bootstrap_seed"],
            "resamples": policy["bootstrap_resamples"],
        },
        "cases": by_case,
    }

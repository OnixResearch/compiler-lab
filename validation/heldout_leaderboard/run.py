#!/usr/bin/env python3
"""Offline evaluator commands. Keep the lock, seal, and receipt digests outside the bundle.

Order: validate and pin the lock before submissions. Seal all ledgers before any
private checks. Archive native comparison snapshots and child receipts, then pin
the receipt index. Replay uses the original selections and cannot open attempts.

The object directory is flat: each file name is its SHA-256. Replay accepts only
owner digests supplied out of band. A digest from the submitted bundle is not
an owner attestation. Supply timing pins from the independent supervisor owner.

The receipt index has baseline case lists and entrant case records. Each
entrant case has a comparison snapshot digest and two lists, first and final.
Lists use the locked replicate order. Null items indicate missing receipts.
A native receipt object maps native bundle file names to object digests.
With exact proof policy, retain separately checked first and baseline receipts
if the comparison only checks proofs for the final source.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from baseline import assemble, source
from native import HOST_TOOLS, Replay, physical_host
from protocol import (MIB, POSITIONS, Objects, compact, digest, fields, json_value, pinned, read,
                      require, selection, sha, validate_lock)
from timing import summarize, validate_policy

BAD_RECORD = (OSError, ValueError, TypeError, KeyError, AttributeError, OverflowError, RecursionError,
              subprocess.SubprocessError)


def load_lock(path, expected, objects):
    lock = pinned(path, expected)
    cases, overlap = validate_lock(lock, objects)
    if lock["timing"] is not None:
        validate_policy(lock["timing"])
        require(lock["timing"]["host_sha256"] == lock["host"]["physical_host_sha256"] and
                lock["timing"]["bootstrap_resamples"] <= 10000, "Timing host or resample limit differs")
    require(sum(len(group[3]) for group in cases.values()) <= 256, "Too many scheduled replicas")
    return lock, cases, overlap


def index_identity(index, lock_sha, seal_sha):
    fields(index, "schema kind lock_sha256 seal_sha256 baseline entrants", "Invalid receipt index")
    require(type(index["schema"]) is int and index["schema"] == 1 and index["kind"] == "heldout-leaderboard-receipts" and
            index["lock_sha256"] == lock_sha and index["seal_sha256"] == seal_sha and
            isinstance(index["baseline"], dict) and isinstance(index["entrants"], dict), "Receipt index differs from seal")


def check_snapshot(snap, locked, ledger, objects):
    fields(snap, "schema policy ledger feedback scored feedback_only", "Invalid comparison snapshot")
    group, partition_id, policy, private = locked
    require(snap["schema"] == 1 and snap["feedback_only"] is False and snap["policy"] == policy and
            compact(snap["scored"]) == compact(private) and
            compact(snap["feedback"]) == compact(objects.json(group["feedback"])), "Comparison partition or score stage differs")
    history = snap["ledger"]
    fields(history, "comparison_identity submissions feedback_calls finalized", "Invalid native ledger")
    require(history["finalized"] is True and history["comparison_identity"] == partition_id and
            history["feedback_calls"] == ledger["feedback_calls"] and
            len(history["submissions"]) == len(ledger["submissions"]), "Comparison ledger differs from seal")
    for row, item in zip(history["submissions"], ledger["submissions"]):
        fields(row, "assembly assembly_sha256 metadata", "Invalid native source record")
        require(isinstance(row["assembly"], list) and len(row["assembly"]) <= MIB and
                (row["metadata"] is None or isinstance(row["metadata"], list) and len(row["metadata"]) <= MIB),
                "Invalid comparison source bytes")
        require(sha(bytes(row["assembly"])) == row["assembly_sha256"] == item["assembly_sha256"] and
                (sha(bytes(row["metadata"])) if row["metadata"] is not None else None) == item["metadata_sha256"],
                "Retained comparison source differs from seal")


def rank(rows, metric, *, reverse=False):
    result = sorted(rows, key=lambda row: row[metric], reverse=reverse)
    previous, current = None, None
    for i, row in enumerate(result, 1):
        if row[metric] != previous:
            current, previous = i, row[metric]
        row["rank"] = current
    return result


def arranged(receipts, size, index):
    require(isinstance(receipts, list) and len(receipts) <= size, "Native receipt coverage differs")
    return receipts[index] if index < len(receipts) else None


def owner_samples(path, pin, supervisor, lock, ids):
    policy = lock["timing"]
    if policy is None or path is None or not pin or not supervisor:
        return None, "qualified_owner_evidence_unavailable"
    try:
        value = pinned(path, pin)
        fields(value, "schema kind lock_sha256 seal_sha256 receipts_sha256 supervisor_sha256 samples",
               "Invalid owner timing index")
        require(value["schema"] == 1 and value["kind"] == "heldout-leaderboard-owner-timing" and
                value["supervisor_sha256"] == supervisor == policy["supervisor_sha256"] and
                all(value[key] == item for key, item in ids.items()) and isinstance(value["samples"], dict),
                "Timing owner identity differs")
        return value["samples"], None
    except BAD_RECORD:
        return None, "invalid_owner_evidence"


def score(lock, cases, overlap, seal, selected, index, objects, replay, ids, timings, timing_reason):
    """Project results after the replay adapter verifies native receipts."""
    require(index["baseline"].keys() <= cases.keys() and index["entrants"].keys() <= selected.keys(),
            "Receipt index contains work outside the lock")
    expected = sum(len(row[3]) for row in cases.values())
    baselines, entries = {}, {}
    size_tables, timing_tables = ({p: [] for p in POSITIONS} for _ in range(2))

    def attempt(pin, private, semantic, source_id):
        if pin is None:
            return {"outcome": "receipt_missing"}
        try:
            require(digest(pin), "Invalid receipt pin")
            return replay(pin, private, semantic, source_id)
        except BAD_RECORD:
            return {"outcome": "receipt_invalid"}

    def decision(name, index, result):
        item = {"case": name, "replicate": index, "outcome": result["outcome"]}
        if result["outcome"] == "pass":
            item["image"] = result["image"]
        return item

    for name, (group, _, policy, private) in cases.items():
        receipts = index["baseline"].get(name, [])
        try:
            replay.check_baseline(group, private)
            baselines[name] = [attempt(arranged(receipts, len(private), i), case, policy["semantic_identity"],
                                       {"assembly_sha256": group["baseline_assembly_sha256"], "metadata_sha256": None})
                               for i, case in enumerate(private)]
        except BAD_RECORD:
            baselines[name] = [{"outcome": "baseline_identity_or_evidence_invalid"} for _ in private]

    for entrant, ledgers in selected.items():
        history = index["entrants"].get(entrant, {})
        require(isinstance(history, dict) and history.keys() <= cases.keys(), "Unknown comparison case")
        rows, schedules = ({p: [] for p in POSITIONS} for _ in range(2))
        for name, locked in cases.items():
            _, _, policy, private = locked
            sources = ledgers[name]
            try:
                record = history[name]
                fields(record, "comparison first final", "Invalid comparison receipts")
                check_snapshot(objects.json(record["comparison"]), locked, seal["ledgers"][entrant][name], objects)
            except BAD_RECORD:
                record = None
            for pos in POSITIONS:
                for i, case in enumerate(private):
                    if sources[pos] is None:
                        result = {"outcome": "submission_missing"}
                    elif record is None:
                        result = {"outcome": "comparison_missing_or_invalid"}
                    else:
                        try:
                            pin = arranged(record[pos], len(private), i)
                            result = attempt(pin, case, policy["semantic_identity"], sources[pos])
                        except BAD_RECORD:
                            result = {"outcome": "receipt_invalid"}
                    base = baselines[name][i]
                    item = decision(name, i, result)
                    item["baseline_outcome"] = base["outcome"]
                    if result["outcome"] == base["outcome"] == "pass":
                        if result["expected"] == base["expected"]:
                            item["baseline_image"] = base["image"]
                            schedules[pos].append({"case": name, "replicate": i, "case_sha256": sha(compact(case)),
                                                   "candidate_sha256": result["image"]["sha256"],
                                                   "baseline_sha256": base["image"]["sha256"],
                                                   "batch_inputs": len(case["inputs"])})
                        else:
                            item["baseline_outcome"] = "reference_differs"
                    rows[pos].append(item)

        entry = {"declared_model": lock["entrants"][entrant], "generation_metadata_trusted": False,
                 "attempts_by_case": {k: {f: v[f] for f in ("attempts", "feedback_calls")} for k, v in ledgers.items()}}
        entries[entrant] = entry
        for pos in POSITIONS:
            records = rows[pos]
            entry[pos] = {"passes": sum(row["outcome"] == "pass" for row in records), "scheduled": expected,
                          "rows": records, "timing": timing_reason}
            if len(schedules[pos]) != expected:
                entry[pos]["timing"] = "ineligible_incomplete_correctness_or_baseline"
                continue
            size_tables[pos].append({"entrant": entrant, "bytes": sum(row["image"]["bytes"] for row in records),
                                     "baseline_bytes": sum(row["baseline_image"]["bytes"] for row in records)})
            if timings is None:
                continue
            try:
                samples = timings.get(entrant, {}).get(pos)
                if samples is None:
                    entry[pos]["timing"] = "owner_samples_missing"
                    continue
                measurement = summarize(lock["timing"], objects.json(samples), schedules[pos])
                entry[pos]["timing"] = "available"
                timing_tables[pos].append({"entrant": entrant, **measurement})
            except BAD_RECORD:
                entry[pos]["timing"] = "owner_samples_invalid"
    return {"schema": 1, "kind": "heldout-leaderboard", **ids, "host": lock["host"], "budgets": lock["budgets"],
            "tools": lock["tools"], "proof_policy": lock["proof"]["policy"], "byte_overlap": overlap,
            "baseline": {"name": lock["baseline"]["name"], "rows": [decision(name, i, outcome)
                         for name, items in baselines.items() for i, outcome in enumerate(items)]}, "entrants": entries,
            "size_ranks": {k: rank(v, "bytes") for k, v in size_tables.items()}, "timing_policy": lock["timing"],
            "timing_ranks": {k: rank(v, "geomean_speedup", reverse=True) for k, v in timing_tables.items()}}


def paths_for(options):
    return {role: getattr(options, role) for role in ("compiler_lab", "assembler", "objdump", "clang")}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    commands = ap.add_subparsers(dest="command", required=True)
    commands.add_parser("prerequisites", help="Report local tool availability. Do not score a cell.")
    emit = commands.add_parser("baseline", help="Emit standalone C and Clang -O2 assembly from a public case.")
    for key in ("case", "clang", "source-out", "assembly-out"):
        emit.add_argument(f"--{key}", type=Path, required=True)
    emit.add_argument("--target", required=True)
    emit.add_argument("--flag", action="append", default=[])
    for mode in ("lock", "seal", "replay"):
        sub = commands.add_parser(mode)
        for name in (["lock"] + (["seal"] if mode != "lock" else []) + (["receipts"] if mode == "replay" else [])):
            sub.add_argument(f"--{name}", type=Path, required=True)
            sub.add_argument(f"--{name}-sha256", required=True, help="Digest from the evaluator outside the bundle")
        sub.add_argument("--objects", type=Path, required=True)
        if mode == "replay":
            for name in ("compiler-lab", "assembler", "objdump", "clang", "out"):
                sub.add_argument(f"--{name}", type=Path, required=True)
            sub.add_argument("--proofs-root", type=Path)
            sub.add_argument("--owner-timing", type=Path)
            sub.add_argument("--owner-timing-sha256", help="Independent owner digest outside the native receipt index")
            sub.add_argument("--qualified-supervisor-sha256", help="Digest from the operator's qualification record")
    args = ap.parse_args(argv)
    try:
        if args.command == "prerequisites":
            host = physical_host()
            isolation = HOST_TOOLS["darwin" if host["os"] == "macos" else "linux"]
            print(json.dumps({"host": host,
                              "compiler_lab_on_path": bool(shutil.which("compiler-lab")),
                              "compiler_lab_local_release": (Path(__file__).resolve().parents[2] /
                                                             "target/release/compiler-lab").is_file(),
                              "clang_on_path": bool(shutil.which("clang")),
                              "llvm_objdump_on_path": bool(shutil.which("llvm-objdump")),
                              "isolation_tool_present": Path(isolation).is_file(),
                              "qualified_supervisor": "operator qualification and owner evidence required"}, indent=2))
            return 0
        if args.command == "baseline":
            code = source(json_value(read(args.case, MIB)))
            asm = assemble(code, args.clang.absolute(), args.target, args.flag, 60)
            for path, content in ((args.source_out, code), (args.assembly_out, asm)):
                with path.open("xb") as stream:
                    stream.write(content)
            print(json.dumps({"c_sha256": sha(code), "assembly_sha256": sha(asm)}))
            return 0
        objects = Objects(args.objects)
        lock, cases, overlap = load_lock(args.lock, args.lock_sha256, objects)
        ids = {"lock_sha256": args.lock_sha256}
        if args.command != "lock":
            seal = pinned(args.seal, args.seal_sha256)
            selected = selection(seal, lock, args.lock_sha256, cases, objects)
            ids["seal_sha256"] = args.seal_sha256
        if args.command == "replay":
            index = pinned(args.receipts, args.receipts_sha256)
            index_identity(index, args.lock_sha256, args.seal_sha256)
            ids["receipts_sha256"] = args.receipts_sha256
            samples, reason = owner_samples(args.owner_timing, args.owner_timing_sha256,
                                           args.qualified_supervisor_sha256, lock, ids)
            with tempfile.TemporaryDirectory(prefix="heldout-replay-") as tmp:
                root = Path(tmp).resolve()
                replay = Replay(lock, objects, paths_for(args), args.proofs_root.resolve() if args.proofs_root else None, root)
                report = score(lock, cases, overlap, seal, selected, index, objects, replay, ids, samples, reason)
            report["owner_timing_sha256"] = args.owner_timing_sha256 if samples is not None else None
            # Exclusive output keeps the lock, seal, receipts, and old summaries intact.
            with args.out.open("xb") as out:
                out.write(compact(report, sort=True) + b"\n")
            return 0
        print(json.dumps({**ids, "scheduled": sum(len(group[3]) for group in cases.values()), "byte_overlap": overlap}))
        return 0
    except BAD_RECORD:
        print("Held-out leaderboard: invalid evidence or unavailable locked prerequisites", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())

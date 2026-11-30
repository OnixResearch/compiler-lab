#!/usr/bin/env python3
"""Run matched baseline and candidate batches under one supervisor.

The supervisor process owns the monotonic clock and the completion counter.
A worker process maps the sealed image bytes. The worker runs one batch for
each command and validates each return value against the case final rule.
The supervisor measures the dispatch write and the completion read. The
supervisor does not use runner timing telemetry.
"""
import argparse
import ctypes
import json
import os
from pathlib import Path
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from statistics import median

from protocol import (MIB, POSITIONS, Objects, compact, fields, pinned, require, selection, sha,
                      validate_lock)
from timing import SCHEMA, policy_digest, summarize, validate_policy

HERE = Path(__file__).resolve()
KIND = "heldout-leaderboard-owner-timing"
RAW_KIND = "heldout-leaderboard-owner-timing-raw"
SUMMARY_KIND = "heldout-leaderboard-owner-timing-summary"
WORKER = r'''
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <mach/mach.h>
#include <mach/thread_policy.h>

typedef uint64_t (*fn_t)(uint64_t, uint64_t);

static void die(const char *message) {
    perror(message);
    _exit(2);
}

static void read_all(int fd, void *buffer, size_t count) {
    unsigned char *p = buffer;
    while (count) {
        ssize_t got = read(fd, p, count);
        if (got <= 0) _exit(3);
        p += got;
        count -= (size_t)got;
    }
}

static void write_all(int fd, const void *buffer, size_t count) {
    const unsigned char *p = buffer;
    while (count) {
        ssize_t put = write(fd, p, count);
        if (put <= 0) _exit(3);
        p += put;
        count -= (size_t)put;
    }
}

static fn_t load(const char *path) {
    FILE *file = fopen(path, "rb");
    if (file == NULL) die(path);
    if (fseek(file, 0, SEEK_END)) die("seek");
    long length = ftell(file);
    if (length <= 0 || length > 16384) _exit(4);
    void *page = mmap(NULL, 16384, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (page == MAP_FAILED) die("mmap");
    rewind(file);
    if (fread(page, 1, (size_t)length, file) != (size_t)length) die("read");
    fclose(file);
    if (mprotect(page, 16384, PROT_READ | PROT_EXEC)) die("mprotect");
    __builtin___clear_cache((char *)page, (char *)page + 16384);
    return (fn_t)page;
}

static uint64_t batch(fn_t function, const uint64_t *input, size_t count, int repetitions) {
    uint64_t accumulator = 0;
    for (int pass = 0; pass < repetitions; pass++) {
        for (size_t index = 0; index < count; index++) {
            uint64_t x = input[2 * index];
            uint64_t y = input[2 * index + 1];
            uint64_t expected = x ^ ((y << 17) | (y >> 47));
            uint64_t got = function(x, y);
            if (got != expected) _exit(5);
            accumulator ^= got;
        }
    }
    return accumulator;
}

int main(int argc, char **argv) {
    if (argc != 5) _exit(2);
    thread_affinity_policy_data_t affinity = {0};
    thread_policy_set(mach_thread_self(), THREAD_AFFINITY_POLICY,
                      (thread_policy_t)&affinity, THREAD_AFFINITY_POLICY_COUNT);
    fn_t baseline = load(argv[1]);
    fn_t candidate = load(argv[2]);
    FILE *file = fopen(argv[3], "rb");
    if (file == NULL) die(argv[3]);
    uint64_t input[256];
    size_t words = fread(input, sizeof(uint64_t), 256, file);
    fclose(file);
    if (words != 256) _exit(6);
    int repetitions = atoi(argv[4]);
    if (repetitions < 1) _exit(7);
    unsigned char command;
    for (;;) {
        read_all(STDIN_FILENO, &command, 1);
        if (command == 'Q') return 0;
        unsigned char ack = 6;
        if (command == 'B') batch(baseline, input, 128, repetitions);
        else if (command == 'C') batch(candidate, input, 128, repetitions);
        else if (command != 'P') ack = 21;
        write_all(STDOUT_FILENO, &ack, 1);
    }
}
'''


def fail(message):
    raise SystemExit("supervisor: " + message)


def free_bytes():
    return shutil.disk_usage("/").free


def write_exact(fd, data):
    while data:
        count = os.write(fd, data)
        if count <= 0:
            raise OSError("short write to the worker")
        data = data[count:]


def read_exact(fd, count, timeout):
    chunks = []
    while count:
        ready, _, _ = select.select([fd], [], [], timeout)
        if not ready:
            raise TimeoutError("worker completion timeout")
        chunk = os.read(fd, count)
        if not chunk:
            raise EOFError("worker completion channel closed")
        chunks.append(chunk)
        count -= len(chunk)
    return b"".join(chunks)


def set_affinity(tag):
    try:
        libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        libc.mach_thread_self.restype = ctypes.c_uint
        libc.thread_policy_set.argtypes = [ctypes.c_uint, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint]
        libc.thread_policy_set.restype = ctypes.c_int

        class Data(ctypes.Structure):
            _fields_ = [("affinity_tag", ctypes.c_int)]

        data = Data(tag)
        thread = libc.mach_thread_self()
        result = libc.thread_policy_set(thread, 4, ctypes.byref(data), 1)
        return result == 0
    except (OSError, AttributeError):
        return False


def compile_worker(directory, clang):
    source = directory / "worker.c"
    source.write_text(WORKER)
    binary = directory / "worker"
    version = subprocess.run([str(clang), "--version"], capture_output=True, text=True, timeout=30)
    require(version.returncode == 0, "clang --version failed")
    build = subprocess.run([str(clang), "-O2", "-o", str(binary), str(source)],
                           capture_output=True, text=True, timeout=120)
    require(build.returncode == 0, "worker compile failed: " + build.stderr.strip())
    return binary, sha(source.read_bytes()), version.stdout.splitlines()[0]


def image_from_receipt(objects, pin, lock, case, assembly_sha):
    receipt = objects.json(pin)
    require(isinstance(receipt, dict), "invalid receipt object")
    for name in ("report.json", "native-artifact.json", "object-inspection.json", "case.json", "candidate.s"):
        require(name in receipt, "receipt lacks " + name)
    require(objects.json(receipt["case.json"]) == case, "receipt case differs from the private case")
    require(receipt["candidate.s"] == assembly_sha, "receipt assembly differs from the sealed source")
    report = objects.json(receipt["report.json"])
    require(report.get("outcome") == "pass", "receipt did not pass")
    inspection = objects.json(receipt["object-inspection.json"])
    require(inspection.get("admitted") is True and inspection.get("entry_at_start") is True,
            "receipt image did not admit the entry at the text start")
    artifact = objects.json(receipt["native-artifact.json"])
    require(artifact.get("target") == lock["host"]["target"], "artifact target differs from the lock")
    require(artifact.get("call_convention") == lock["host"]["abi"], "artifact ABI differs from the lock")
    values = artifact.get("bytes")
    require(isinstance(values, list) and all(type(value) is int and 0 <= value <= 255 for value in values),
            "artifact bytes are invalid")
    data = bytes(values)
    require(0 < len(data) <= MIB and len(data) % 4 == 0, "image size is invalid")
    require(sha(data) == report.get("bytes_sha256"), "image digest differs from the report")
    require(report.get("artifact_size") == len(data), "image size differs from the report")
    return {"sha256": sha(data), "data": data, "case": receipt["case.json"],
            "assembly": receipt["candidate.s"], "bytes": len(data)}


def check_index(index, lock_sha, seal_sha):
    fields(index, "schema kind lock_sha256 seal_sha256 baseline entrants", "Invalid receipt index")
    require(type(index["schema"]) is int and index["schema"] == 1 and
            index["kind"] == "heldout-leaderboard-receipts" and
            index["lock_sha256"] == lock_sha and index["seal_sha256"] == seal_sha and
            isinstance(index["baseline"], dict) and isinstance(index["entrants"], dict),
            "Receipt index differs from the lock or seal")


def check_case(case):
    require(isinstance(case, dict) and case.get("schema") == 1, "unsupported case schema")
    require(case.get("steps") == [], "unsupported case steps")
    require(case.get("buffers") is None, "unsupported buffered case")
    inputs = case.get("inputs")
    require(isinstance(inputs, list) and len(inputs) == 128, "unexpected input count")
    require(all(isinstance(pair, list) and len(pair) == 2 and
                all(type(value) is int and 0 <= value < 2**64 for value in pair)
                for pair in inputs), "invalid input pair")
    return inputs


def build_targets(lock, objects, receipts, selected, cases):
    targets, reasons = {}, {}
    for entrant in lock["entrants"]:
        for position in POSITIONS:
            schedule, payload = [], []
            try:
                for name, (group, _, _, private) in cases.items():
                    source = selected[entrant][name][position]
                    if source is None:
                        raise ValueError("no sealed source")
                    baseline_pins = receipts["baseline"][name]
                    candidate_pins = receipts["entrants"][entrant][name][position]
                    for replicate, case in enumerate(private):
                        inputs = check_case(case)
                        case_sha = sha(compact(case))
                        baseline = image_from_receipt(objects, baseline_pins[replicate], lock, case,
                                                      group["baseline_assembly_sha256"])
                        candidate = image_from_receipt(objects, candidate_pins[replicate], lock, case,
                                                       source["assembly_sha256"])
                        schedule.append({"case": name, "replicate": replicate, "case_sha256": case_sha,
                                         "candidate_sha256": candidate["sha256"],
                                         "baseline_sha256": baseline["sha256"],
                                         "batch_inputs": len(inputs)})
                        payload.append((inputs, baseline["data"], candidate["data"]))
            except (OSError, ValueError, TypeError, KeyError, IndexError) as error:
                reasons[entrant, position] = str(error)
                continue
            targets[entrant, position] = (schedule, payload)
    return targets, reasons


def ping(stdin_fd, stdout_fd, timeout):
    start = time.monotonic_ns()
    write_exact(stdin_fd, b"P")
    ack = read_exact(stdout_fd, 1, timeout)
    end = time.monotonic_ns()
    require(ack == b"\x06", "worker rejected a ping")
    return end - start


def run_row(binary, policy, row, inputs, baseline, candidate, state, timeout):
    directory = Path(tempfile.mkdtemp(prefix="heldout-batch-", dir=state["temp"]))
    try:
        (directory / "baseline.bin").write_bytes(baseline)
        (directory / "candidate.bin").write_bytes(candidate)
        (directory / "inputs.bin").write_bytes(b"".join(struct.pack("<QQ", x, y) for x, y in inputs))
        process = subprocess.Popen(
            [str(binary), str(directory / "baseline.bin"), str(directory / "candidate.bin"),
             str(directory / "inputs.bin"), str(policy["batch_repetitions"])],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        stdin_fd = process.stdin.fileno()
        stdout_fd = process.stdout.fileno()
        pairs = []
        try:
            for index in range(policy["warmup_pairs"] + policy["timed_pairs"]):
                order = ("baseline", "candidate") if index % 2 == 0 else ("candidate", "baseline")
                pair = []
                for role in order:
                    overhead = ping(stdin_fd, stdout_fd, timeout)
                    require(overhead <= policy["timeout_ns"], "measured overhead exceeds the timeout")
                    start = time.monotonic_ns()
                    require(start > state["previous_end"], "supervisor clock did not advance")
                    write_exact(stdin_fd, b"B" if role == "baseline" else b"C")
                    ack = read_exact(stdout_fd, 1, timeout)
                    end = time.monotonic_ns()
                    require(ack == b"\x06", "worker rejected a completion")
                    require(end > start and end - start <= policy["timeout_ns"], "sample exceeds the timeout")
                    state["count"] += policy["batch_repetitions"] * row["batch_inputs"]
                    state["previous_end"] = end
                    pair.append({"role": role, "dispatch_count": state["count"],
                                 "completion_count": state["count"], "validated_count": state["count"],
                                 "start_ns": start, "end_ns": end, "overhead_ns": overhead,
                                 "correct": True, "abi_ok": True})
                    state["pings"].append({"row": row["case"], "replicate": row["replicate"],
                                           "index": index, "role": role, "ns": overhead})
                pairs.append(pair)
            write_exact(stdin_fd, b"Q")
            process.stdin.close()
            code = process.wait(timeout=5)
            require(code == 0, "worker exit code differs: " + str(code))
        except BaseException:
            process.kill()
            process.wait()
            raise
        stderr = process.stderr.read().decode("utf-8", "replace")
        require(not stderr, "worker wrote to stderr: " + stderr.strip())
        record = dict(row)
        record["pairs"] = pairs
        state["rows"].append(record)
    finally:
        shutil.rmtree(directory, ignore_errors=True)


def run(args):
    require(free_bytes() > 1024**3, "free space is below 1 GiB")
    objects = Objects(args.objects)
    lock = pinned(args.lock, args.lock_sha256)
    policy = lock["timing"]
    require(policy is not None, "the lock has no timing policy")
    validate_policy(policy)
    require(policy["supervisor_sha256"] == sha(HERE.read_bytes()), "supervisor digest differs from the policy")
    require(policy["host_sha256"] == lock["host"]["physical_host_sha256"], "timing host differs from the lock host")
    require(policy["bootstrap_resamples"] <= 10000, "bootstrap resample count exceeds the limit")
    cases, overlap = validate_lock(lock, objects)
    seal = pinned(args.seal, args.seal_sha256)
    selected = selection(seal, lock, args.lock_sha256, cases, objects)
    receipts = pinned(args.receipts, args.receipts_sha256)
    check_index(receipts, args.lock_sha256, args.seal_sha256)

    targets, reasons = build_targets(lock, objects, receipts, selected, cases)
    require(bool(targets), "no entrant has a complete paired schedule")

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "worker.c").write_text(WORKER)
    affinity = {"tag": policy["pinned_cpu"], "supervisor_set": set_affinity(policy["pinned_cpu"]),
                "limit": "macOS uses an affinity tag only. The host does not hard-pin a CPU."}
    timeout = policy["timeout_ns"] / 1e9
    temp = Path(tempfile.mkdtemp(prefix="heldout-supervisor-"))
    results = {}
    try:
        binary, worker_sha, clang_version = compile_worker(temp, args.clang)
        binary_sha = sha(binary.read_bytes())
        for (entrant, position), (schedule, payload) in sorted(targets.items()):
            state = {"count": 0, "previous_end": -1, "rows": [], "pings": [], "temp": str(temp)}
            for row, (inputs, baseline, candidate) in zip(schedule, payload):
                run_row(binary, policy, row, inputs, baseline, candidate, state, timeout)
            evidence = {"schema": SCHEMA, "policy_sha256": policy_digest(policy),
                        "host_sha256": policy["host_sha256"], "rows": state["rows"]}
            try:
                summary = summarize(policy, evidence, schedule)
            except (ValueError, TypeError, KeyError, ZeroDivisionError) as error:
                fail("paired samples are invalid: " + str(error))
            evidence_bytes = compact(evidence)
            evidence_sha = sha(evidence_bytes)
            target = Path(args.objects) / evidence_sha
            if target.exists():
                require(target.read_bytes() == evidence_bytes, "evidence object collision")
            else:
                target.write_bytes(evidence_bytes)
            results[entrant, position] = {"schedule": schedule, "evidence": evidence,
                                          "evidence_sha256": evidence_sha, "summary": summary,
                                          "pings": state["pings"]}
    finally:
        shutil.rmtree(temp, ignore_errors=True)

    samples = {}
    for (entrant, position), item in sorted(results.items()):
        samples.setdefault(entrant, {})[position] = item["evidence_sha256"]
    receipt = {"schema": 1, "kind": KIND, "lock_sha256": args.lock_sha256,
               "seal_sha256": args.seal_sha256, "receipts_sha256": args.receipts_sha256,
               "supervisor_sha256": policy["supervisor_sha256"], "samples": samples}
    receipt_bytes = (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode()
    receipt_path = args.out / "owner-timing.json"
    receipt_path.write_bytes(receipt_bytes)
    receipt_sha = sha(receipt_bytes)
    (args.out / "receipt.sha256").write_text(receipt_sha + "\n")

    all_pings = [item["ns"] for result in results.values() for item in result["pings"]]
    report = {"schema": 1, "kind": SUMMARY_KIND, "supervisor_sha256": policy["supervisor_sha256"],
              "policy_sha256": policy_digest(policy), "host_sha256": policy["host_sha256"],
              "lock_sha256": args.lock_sha256, "seal_sha256": args.seal_sha256,
              "receipts_sha256": args.receipts_sha256, "owner_timing_sha256": receipt_sha,
              "clock": policy["clock"], "clock_scope": policy["clock_scope"],
              "interval_method": {"method": "percentile bootstrap", "seed": policy["bootstrap_seed"],
                                  "resamples": policy["bootstrap_resamples"],
                                  "unit": "resample complete case groups, then pairs within a replicate"},
              "overhead": {"method": "empty worker round trip before each sample",
                           "count": len(all_pings), "median_ns": median(all_pings),
                           "max_ns": max(all_pings)},
              "worker": {"source_sha256": worker_sha, "clang": clang_version,
                         "binary_sha256": binary_sha},
              "affinity": affinity, "skipped": [{"entrant": key[0], "position": key[1], "reason": value}
                                                for key, value in sorted(reasons.items())],
              "targets": {entrant: {position: {"schedule": item["schedule"],
                                               "evidence_sha256": item["evidence_sha256"],
                                               "summary": item["summary"]}
                                    for (name, position), item in results.items() if name == entrant}
                          for entrant in samples},
              "disk_free_bytes": {"start": free_bytes(), "end": free_bytes()},
              "limitations": ["The supervisor is local. The owner digest is not a third-party attestation.",
                              "macOS provides an affinity tag. The host does not hard-pin a CPU.",
                              "The measured latency includes the supervisor and worker round trip."]}
    summary_bytes = (json.dumps(report, indent=2, sort_keys=True) + "\n").encode()
    (args.out / "summary.json").write_bytes(summary_bytes)
    raw = {"schema": 1, "kind": RAW_KIND, "supervisor_sha256": policy["supervisor_sha256"],
           "policy": policy, "worker": report["worker"], "affinity": affinity,
           "targets": {entrant: {position: {"schedule": item["schedule"],
                                            "evidence_sha256": item["evidence_sha256"],
                                            "evidence": item["evidence"],
                                            "pings": item["pings"]}
                                 for (name, position), item in results.items() if name == entrant}
                       for entrant in samples},
           "skipped": report["skipped"],
           "commands": [" ".join(sys.argv)],
           "disk_free_bytes": report["disk_free_bytes"]}
    (args.out / "raw-samples.json").write_bytes((json.dumps(raw, indent=2, sort_keys=True) + "\n").encode())
    require(free_bytes() > 1024**3, "free space fell below 1 GiB")
    print(json.dumps({"owner_timing_sha256": receipt_sha, "supervisor_sha256": policy["supervisor_sha256"],
                      "samples": samples, "skipped": report["skipped"]}, indent=2, sort_keys=True))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("lock", "seal", "receipts", "objects", "out", "clang"):
        parser.add_argument("--" + name, type=Path, required=True)
    for name in ("lock", "seal", "receipts"):
        parser.add_argument("--" + name + "-sha256", required=True)
    run(parser.parse_args(argv))
    return 0


if __name__ == "__main__":
    sys.exit(main())

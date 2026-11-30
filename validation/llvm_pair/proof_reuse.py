#!/usr/bin/env python3
"""Verify local LLVM pair inputs and require a new llvm-pair verdict."""

import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path


ROLES = ("source", "target")


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"),
                      ensure_ascii=True, allow_nan=False).encode("ascii")


def identity(tag, data):
    return hashlib.sha256(b"compiler-lab.proof-reuse/v1\0" + tag.encode("ascii")
                          + b"\0" + data).hexdigest()


def read_json(path):
    return json.loads(path.read_bytes())


def tool_digest(path):
    with path.open("rb") as stream:
        digest = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def pair_key(request, modules, observation, emitter, checker):
    binding = {
        "request": request,
        "ordered_subjects": [identity("llvm-ir", modules[role]) for role in ROLES],
        "observation": observation,
        "emitter": emitter,
        "checker": checker,
    }
    return identity("directed-llvm-pair", canonical(binding)), binding


def lookup(entry, binding):
    try:
        entry.lstat()
    except FileNotFoundError:
        return None
    manifest = read_json(entry / "manifest.json")
    if canonical(manifest["binding"]) != canonical(binding):
        raise ValueError("relation binding mismatch")
    modules = {role: (entry / f"{role}.ll").read_bytes() for role in ROLES}
    if [identity("llvm-ir", modules[role]) for role in ROLES] != binding["ordered_subjects"]:
        raise ValueError("module digest mismatch")
    report = (entry / "historical.json").read_bytes()
    if identity("checker-report", report) != manifest["historical_digest"]:
        raise ValueError("historical report digest mismatch")
    return modules, json.loads(report)


def publish(entry, binding, modules, report):
    entry.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".publish-", dir=entry.parent) as tmp:
        stage = Path(tmp) / "entry"
        stage.mkdir()
        (stage / "manifest.json").write_bytes(canonical({
            "binding": binding,
            "historical_digest": identity("checker-report", report),
        }))
        for role in ROLES:
            (stage / f"{role}.ll").write_bytes(modules[role])
        (stage / "historical.json").write_bytes(report)
        try:
            stage.rename(entry)
        except OSError:
            # A concurrent publisher can win. Accept only a complete valid entry.
            if lookup(entry, binding) is None:
                raise


def run(args):
    request = read_json(args.request)
    modules = {}
    for role in ROLES:
        path = request[f"{role}_module"].pop("path")
        modules[role] = (args.request.parent / path).read_bytes()
    clang = args.clang.resolve(strict=True)
    compiler = args.compiler_lab.resolve(strict=True)
    # Keep the named clang path for PATH lookup, even if it is a symlink.
    clang_path = args.clang.absolute()
    if clang_path.name != "clang":
        raise ValueError("--clang must name a clang executable")
    options = ["validate", "llvm-pair", "--timeout-ms", str(args.timeout_ms)]
    checker = {
        "compiler_lab_sha256": tool_digest(compiler),
        "alive_tv_sha256": args.alive_tv_sha256,
        "clang_sha256": tool_digest(clang),
        "options": options,
    }
    key, binding = pair_key(request, modules, read_json(args.observation),
                            {"sha256": args.emitter_sha256, "options": args.emitter_arg}, checker)
    entry = args.store / "relations" / key
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {"schema": 1, "alias": args.alias, "relation_key": key,
               "cache": "miss", "historical": None, "fresh": None, "accepted": False}
    try:
        try:
            hit = lookup(entry, binding)
        except (OSError, ValueError, TypeError, KeyError) as error:
            receipt["cache"] = "rejected"
            receipt["detail"] = str(error)
            return False
        if hit is not None:
            modules, receipt["historical"] = hit
            receipt["cache"] = "hit"
        alive = args.alive_tv.absolute()
        if not alive.is_file() or not os.access(alive, os.X_OK):
            receipt["fresh"] = {"status": "checker-unavailable"}
            return False
        if tool_digest(alive) != args.alive_tv_sha256:
            receipt["fresh"] = {"status": "checker-identity-mismatch"}
            return False
        inputs = args.out / "inputs"
        inputs.mkdir()
        # Use the verified snapshot rather than passing mutable cache paths.
        staged_request = dict(request)
        for role in ROLES:
            name = f"{role}.ll"
            (inputs / name).write_bytes(modules[role])
            field = f"{role}_module"
            staged_request[field] = dict(request[field], path=name)
        request_path = inputs / "request.json"
        request_path.write_bytes(canonical(staged_request))
        fresh = args.out / "checker"
        env = dict(os.environ, PATH=str(clang_path.parent) + os.pathsep + os.defpath)
        with (args.out / "checker.log").open("wb") as log:
            process = subprocess.run(
                [str(compiler), *options, "--request", str(request_path.absolute()),
                 "--out", str(fresh.absolute()), "--alive-tv", str(alive)],
                env=env, stdout=log, stderr=subprocess.STDOUT, check=False,
                timeout=args.timeout_ms / 1000 * 4 + 30,
            )
        report_path = fresh / "report.json"
        report_bytes = report_path.read_bytes()
        report = json.loads(report_bytes)
        receipt["fresh"] = {"status": "completed", "exit_code": process.returncode,
                            "report": "checker/report.json"}
        accepted = (process.returncode == 0 and report.get("outcome") == "pass"
                    and (report.get("checker") or {}).get("outcome") == "sound")
        if accepted and hit is None:
            publish(entry, binding, modules, report_bytes)
        receipt["accepted"] = accepted
        return accepted
    except (OSError, ValueError, TypeError, subprocess.TimeoutExpired) as error:
        receipt["fresh"] = {"status": "error", "detail": str(error)}
        return False
    finally:
        (args.out / "receipt.json").write_bytes(canonical(receipt) + b"\n")


def sha256(value):
    if not re.fullmatch(r"[0-9a-f]{64}", value):
        raise argparse.ArgumentTypeError("expected a lowercase SHA-256 digest")
    return value


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="The observation JSON binds the producer profile to the cache key. "
               "A fresh verdict covers only the existing llvm-pair request.",
    )
    for name in ("request", "observation", "store", "out", "compiler-lab", "clang", "alive-tv"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--alias", required=True, help="Receipt label only")
    parser.add_argument("--emitter-sha256", type=sha256, required=True,
                        help="Digest of the producer of the supplied modules")
    parser.add_argument("--emitter-arg", action="append", default=[])
    parser.add_argument("--alive-tv-sha256", type=sha256, required=True,
                        help="Expected checker digest, even if the executable is missing")
    parser.add_argument("--timeout-ms", type=int, default=30000)
    args = parser.parse_args()
    try:
        return 0 if run(args) else 1
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Exercise the proof reuse CLI with public LLVM pair fixtures and real tools."""

import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("compiler-lab", "clang", "alive-tv", "out"):
        parser.add_argument("--" + name, required=True, type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    fixture = (Path(__file__).resolve().parents[2] / "src/validation/llvm_pair/fixtures")
    request = json.loads((fixture / "refinement.json").read_bytes())
    for role in ("source", "target"):
        subject = request[f"{role}_module"]
        subject["path"] = str(fixture / subject["path"])

    def write_json(name, value):
        path = out / name
        path.write_text(json.dumps(value))
        return path

    original = write_json("original.json", request)
    renamed = json.loads(original.read_bytes())
    source_alias = out / "another-name.ll"
    source_alias.write_bytes(Path(request["source_module"]["path"]).read_bytes())
    renamed["source_module"]["path"] = str(source_alias)
    alias = write_json("alias.json", renamed)
    reversed_request = dict(request, source_module=request["target_module"],
                            target_module=request["source_module"])
    reverse = write_json("reverse.json", reversed_request)
    final = write_json("final-result.json", {"schema": 1, "profile": "final-result"})
    checksum = write_json("checksum.json", {"schema": 2, "profile": "checksum"})
    checker = out / "alive-tv"
    checker.symlink_to(args.alive_tv.resolve(strict=True))
    pinned = hashlib.sha256(checker.read_bytes()).hexdigest()
    store = out / "store"

    def run(label, req=original, obs=final, expected=False, extra=()):
        dest = out / label
        result = subprocess.run([
            sys.executable, str(Path(__file__).with_name("proof_reuse.py")),
            "--request", str(req), "--observation", str(obs), "--out", str(dest),
            "--store", str(store), "--alias", label, "--clang", str(args.clang),
            "--compiler-lab", str(args.compiler_lab), "--alive-tv", str(checker),
            "--alive-tv-sha256", pinned,
            "--emitter-sha256", hashlib.sha256(b"checked-in LLVM pair fixtures").hexdigest(),
            *extra,
        ], check=False)
        receipt = json.loads((dest / "receipt.json").read_bytes())
        assert receipt["accepted"] is expected, (label, receipt, (dest / "checker.log"))
        assert result.returncode == (0 if expected else 1), (label, result.returncode)
        if expected:
            report = json.loads((dest / receipt["fresh"]["report"]).read_bytes())
            assert report["outcome"] == "pass" and report["checker"]["outcome"] == "sound"
        return receipt

    first = run("first", expected=True)
    assert first["cache"] == "miss" and first["historical"] is None
    key = first["relation_key"]
    hit = run("renamed", req=alias, expected=True)
    assert hit["cache"] == "hit" and hit["relation_key"] == key
    first_report = out / "first" / first["fresh"]["report"]
    assert hit["historical"] == json.loads(first_report.read_bytes())
    for changed in (
        run("reversed", req=reverse, expected=True),
        run("contract", obs=checksum, expected=True),
        run("checker-options", expected=True, extra=("--timeout-ms", "31000")),
        run("emitter-options", expected=True, extra=("--emitter-arg=changed",)),
        run("checker-binary", extra=("--alive-tv-sha256", "0" * 64)),
    ):
        assert changed["cache"] == "miss" and changed["relation_key"] != key
        assert changed["historical"] is None
    checker.unlink()
    missing = run("missing-checker")
    assert missing["cache"] == "hit" and missing["relation_key"] == key
    assert missing["historical"]["checker"]["outcome"] == "sound"
    checker.symlink_to(args.alive_tv.resolve(strict=True))
    assert missing["fresh"]["status"] == "checker-unavailable"
    entry = store / "relations" / key
    (entry / "source.ll").write_bytes(b"tampered")
    rejected = run("tampered")
    assert rejected["cache"] == "rejected" and rejected["fresh"] is None
    assert "module digest mismatch" in rejected["detail"]
    (entry / "manifest.json").unlink()
    partial = run("partial")
    assert partial["cache"] == "rejected" and partial["fresh"] is None
    print(first_report)


if __name__ == "__main__":
    main()

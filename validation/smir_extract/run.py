#!/usr/bin/env python3
"""Build and run the MIR extractor, then check the portable record.

The extractor runs on the pinned nightly with rustc_public. The runner builds
it, extracts the fixture twice, compares the normalized facts, and checks the
inventory and the cross-module call edges against the source.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
RECORD_LIMIT = 4 * 1024 * 1024
RUSTUP_HOME = ROOT / ".devenv/state/rustup"
TOOLCHAIN = "nightly-2026-10-26"
LIB = RUSTUP_HOME / f"toolchains/{TOOLCHAIN}-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/lib"


def build(extractor, binary):
    env = dict(os.environ, RUSTUP_HOME=str(RUSTUP_HOME))
    done = subprocess.run(
        [str(RUSTUP_HOME / f"toolchains/{TOOLCHAIN}-aarch64-apple-darwin/bin/rustc"),
         "--edition", "2024", str(extractor), "-o", str(binary),
         "-L", str(LIB)],
        capture_output=True, text=True, env=env, timeout=1800,
    )
    return done.returncode == 0, (done.stderr or done.stdout)[-600:]


def extract(binary, fixture):
    env = dict(os.environ, DYLD_LIBRARY_PATH=str(LIB))
    import tempfile
    out_dir = tempfile.mkdtemp()
    done = subprocess.run([str(binary), "--edition", "2021", str(fixture), "--crate-type", "lib",
                           "--out-dir", out_dir],
                          capture_output=True, text=True, env=env, timeout=1800)
    lines = [line for line in done.stdout.splitlines() if line.strip().startswith("{")]
    if not lines:
        return None, done.stderr[-400:]
    raw = lines[-1]
    if len(raw.encode()) > RECORD_LIMIT:
        return None, "record over the size limit"
    try:
        return json.loads(raw), done.stderr[-400:]
    except json.JSONDecodeError:
        return None, "record is truncated or malformed"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=Path(__file__).resolve().parent / "receipt.json")
    parser.add_argument("--expect", type=Path)
    parser.add_argument("--charon", default="charon")
    parser.add_argument("--skip-charon", action="store_true")
    args = parser.parse_args()
    source = Path(__file__).resolve().parent
    binary = Path("/tmp/smir_extract_bin")
    version = subprocess.run(
        [str(RUSTUP_HOME / f"toolchains/{TOOLCHAIN}-aarch64-apple-darwin/bin/rustc"), "--version"],
        capture_output=True, text=True).stdout.strip()
    built, error = build(source / "extractor.rs", binary)
    if not built:
        args.out.write_text(json.dumps({"schema": 1, "issue": 196, "outcome": "build-failure",
                                        "error": error}, indent=2) + "\n")
        print(json.dumps({"outcome": "build-failure"}))
        return 1

    first, first_error = extract(binary, source / "fixture.rs")
    second, _ = extract(binary, source / "fixture.rs")
    problems = []
    if first is None or second is None:
        problems.append("no record")
    else:
        for record in (first, second):
            for item in record["items"]:
                if "spans" in item:
                    item["spans"] = ";".join(span.split(": ", 1)[-1] for span in item["spans"].split(";"))
        if first != second:
            problems.append("two extractions differ")
        if args.expect is not None:
            previous = json.loads(args.expect.read_text())
            old = previous.get("record") or {}
            for field in ("options", "crates", "mir_phase"):
                if old.get(field) != first.get(field):
                    problems.append(f"stale identity: {field}")
        instances = [item.get("definition", "") for item in first.get("instances", [])]
        if not any(name.endswith("wrap") for name in instances):
            problems.append("monomorphized wrap instance is missing")
        if "core" not in first.get("crates", "").split(","):
            problems.append("dependency list misses core")
        if not first.get("options"):
            problems.append("options are not recorded")
        names = {item["name"] for item in first["items"]}
        for expected in ("inner::helper", "combine", "wrap", "run"):
            if not any(name.endswith(expected) for name in names):
                problems.append(f"missing {expected}")
        run_item = next((item for item in first["items"] if item["name"].endswith("::run")), None)
        calls = run_item["calls"] if run_item else ""
        if "foreign" not in calls:
            problems.append("the opaque foreign callee is not named in run's calls")
        if any(item["name"].endswith("foreign") for item in first["items"]):
            problems.append("the opaque foreign callee claims a local definition")
        if "inner::helper" not in calls:
            problems.append("run does not name inner::helper")
        if "combine" not in calls:
            problems.append("run does not name combine")

    if args.expect is not None:
        previous = json.loads(args.expect.read_text())
        stale = []
        if previous.get("compiler") != version:
            stale.append("compiler")
        if previous.get("extractor_sha256") != __import__("hashlib").sha256(
                (source / "extractor.rs").read_bytes()).hexdigest():
            stale.append("extractor")

        if stale:
            args.out.write_text(json.dumps({"schema": 1, "issue": 196, "outcome": "stale-identity",
                                            "stale": stale}, indent=2) + "\n")
            print(json.dumps({"outcome": "stale-identity", "stale": stale}))
            return 1

    charon = None
    if not args.skip_charon:
        import tempfile
        work = Path(tempfile.mkdtemp())
        (work / "fixture.rs").write_bytes((source / "fixture.rs").read_bytes())
        run = subprocess.run([args.charon, "rustc", "--", "--crate-type=lib", "--edition", "2021",
                              "fixture.rs"], cwd=work, capture_output=True, text=True, timeout=1800)
        llbc = work / "fixture.llbc"
        charon = {"exit": run.returncode, "version": None, "items": [], "overlap": [],
                  "only_extractor": [], "only_charon": []}
        if llbc.is_file():
            data = json.loads(llbc.read_text())
            charon["version"] = data.get("charon_version")
            translated = data.get("translated") or {}
            names = set()
            for decl in translated.get("fun_decls") or []:
                if not decl:
                    continue
                parts = (decl.get("item_meta") or {}).get("name") or []
                idents = [part["Ident"][0] for part in parts if isinstance(part, dict) and "Ident" in part]
                if idents:
                    names.add("::".join(idents[1:] if len(idents) > 1 else idents))
            charon["items"] = sorted(names)
            extractor_names = {item["name"].split("::", 1)[-1] for item in first["items"]}
            charon["overlap"] = sorted(names & extractor_names)
            charon["only_extractor"] = sorted(extractor_names - names)
            charon["only_charon"] = sorted(names - extractor_names)
            for expected in ("combine", "inner::helper", "run", "wrap"):
                if expected not in charon["overlap"]:
                    problems.append(f"charon overlap missing {expected}")

    truncated = None
    if first is not None:
        raw = json.dumps(first)[: len(json.dumps(first)) // 2]
        try:
            json.loads(raw)
            truncated = "parsed"
        except json.JSONDecodeError:
            truncated = "refused"
    if truncated != "refused":
        problems.append("truncated-record control was accepted")

    import copy
    control = copy.deepcopy(first) if first else None
    control_problems = []
    if control is not None:
        for item in control["items"]:
            item["name"] = item["name"].replace("combine", "renamed")
            item["calls"] = item["calls"].replace("combine", "renamed")
        names = {item["name"] for item in control["items"]}
        run_item = next((item for item in control["items"] if item["name"].endswith("::run")), None)
        if "combine" in run_item["calls"]:
            control_problems.append("control call survived")
        if not any(name.endswith("combine") for name in names):
            control_problems.append("control name survived")
    if not control_problems:
        problems.append("corrupted-record control was accepted")

    receipt = {
        "schema": 1,
        "issue": 196,
        "toolchain": TOOLCHAIN,
        "compiler": version,
        "extractor_sha256": __import__("hashlib").sha256(
            (source / "extractor.rs").read_bytes()).hexdigest(),
        "target": "aarch64-apple-darwin",
        "fixture": "fixture.rs",
        "record": first,
        "charon": charon,
        "problems": problems,
        "control": {"mutated": "call target and item name", "refused": bool(control_problems),
                    "truncation": truncated},
        "record_limit": RECORD_LIMIT,
        "outcome": "pass" if not problems else "fail",
        "limit": ("Definition-level records only. Generic instances and optimized bodies are not covered. "
                  "Numeric compiler ids are not retained."),
    }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps({"outcome": receipt["outcome"], "problems": problems}, indent=2))
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())

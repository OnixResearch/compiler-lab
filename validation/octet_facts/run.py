#!/usr/bin/env python3
"""Collect and compare the bounded Octet compiler fact fixture."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

if __package__:
    from . import octet_policy, projection
else:
    import octet_policy
    import projection

EvidenceError = projection.EvidenceError
require = projection.require

HERE = Path(__file__).resolve().parent
LAB = HERE.parent / "smir_extract"
CAPTURE = "octet-facts-capture/v1"
EXTRACTOR_SHA256 = "1c96ba5dfb73696a273a55a02482fa7515599d4fc4f4125e4d3ce28cb9bf76bc"
OCTET_SOURCE_REV = "49c0d3ec0c3cce50449dfad13800f5ed702e7ee1"
LIMIT = 4 * 1024 * 1024
INPUTS = {"fixture.rs": LAB / "fixture.rs", "Cargo.toml": HERE / "Cargo.toml", "Cargo.lock": HERE / "Cargo.lock"}


def file_digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def unique_fields(fields):
    result = {}
    for key, value in fields:
        require(key not in result, f"duplicate JSON field: {key}")
        result[key] = value
    return result


def read_json(path):
    with path.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    require(len(data) <= LIMIT, f"record exceeds {LIMIT} bytes: {path.name}")
    return json.loads(data, object_pairs_hook=unique_fields)


def save_json(path, record):
    with path.open("x", encoding="utf-8") as stream:
        print(json.dumps(record, indent=2, sort_keys=True), file=stream)


def inventory():
    result = read_json(HERE / "inventory.json")
    require(result["schema"] == "octet-facts-inventory/v1", "unsupported inventory")
    require(file_digest(INPUTS["fixture.rs"]) == result["fixture_sha256"], "retained fixture digest changed")
    return result


def scope(workspace, target):
    expected = inventory()
    files = {name: file_digest(workspace / name) for name in INPUTS}
    wanted = {name: file_digest(path) for name, path in INPUTS.items()}
    require(files == wanted, "source, Cargo manifest, or lockfile differs from the retained fixture")
    # The manifest has one explicit lib target and no dependencies or build script.
    # A Cargo config or an inferred build script would change that input closure.
    require(not (workspace / "build.rs").exists() and not (workspace / ".cargo").exists(), "unexpected Cargo build input")
    return {"files": files, "target": target, "features": expected["features"],
            "default_features": expected["default_features"], "dependencies": expected["dependencies"],
            "inventory_sha256": file_digest(HERE / "inventory.json")}


def invoke(attempt, name, argv, env):
    argv = list(map(str, argv))
    result = {"argv": argv, "outcome": "unavailable", "exit": None}
    with (attempt / f"{name}.stdout").open("xb") as stdout, (attempt / f"{name}.stderr").open("xb") as stderr:
        try:
            done = subprocess.run(argv, cwd=attempt / "workspace", env=env, stdout=stdout,
                                  stderr=stderr, timeout=300, check=False)
            result.update(outcome="success" if done.returncode == 0 else "failed", exit=done.returncode)
        except OSError as error:
            result["detail"] = str(error)
        except subprocess.TimeoutExpired:
            result["outcome"] = "timeout"
    return result


def lab_options(target):
    return f"--crate-name=fixture --edition=2021 --crate-type=lib --target={target} --out-dir"


def collect_lab(args, attempt, capture, env):
    rustc = args.rustc
    require(rustc is not None and args.rustc_commit is not None, "Lab collection needs --rustc and --rustc-commit")
    tools = capture["tools"]
    tools["compiler"] = invoke(attempt, "rustc-version", [rustc, "-vV"], env)
    if tools["compiler"]["outcome"] != "success":
        return tools["compiler"]["outcome"]
    text = (attempt / "rustc-version.stdout").read_text()
    commit = re.search(r"^commit-hash: ([0-9a-f]{40})$", text, re.M)
    host = re.search(r"^host: (\S+)$", text, re.M)
    require(commit and commit[1] == args.rustc_commit and host, "rustc -vV does not match the requested pin")
    capture["compiler_commit"] = commit[1]
    capture["rustc_sha256"] = file_digest(rustc)
    tools["sysroot"] = invoke(attempt, "rustc-sysroot", [rustc, "--print", "sysroot"], env)
    if tools["sysroot"]["outcome"] != "success":
        return tools["sysroot"]["outcome"]
    sysroot = Path((attempt / "rustc-sysroot.stdout").read_text().strip())
    host_lib = sysroot / "lib" / "rustlib" / host[1] / "lib"
    target_lib = sysroot / "lib" / "rustlib" / args.target / "lib"
    drivers = sorted(host_lib.glob("librustc_driver-*.dylib")) + sorted(host_lib.glob("librustc_driver-*.so"))
    if len(drivers) != 1 or not any(target_lib.glob("libcore-*.rlib")):
        capture["detail"] = "matching rustc-dev or target std component is unavailable"
        return "unavailable"
    capture["sysroot"] = {"path": str(sysroot), "driver_sha256": file_digest(drivers[0]),
                          "target_rlibs": {path.name: file_digest(path) for path in sorted(target_lib.glob("*.rlib"))}}
    capture["extractor_sha256"] = file_digest(LAB / "extractor.rs")
    require(capture["extractor_sha256"] == EXTRACTOR_SHA256, "unsupported Lab extractor source")
    binary = attempt / "extractor"
    tools["build"] = invoke(attempt, "extractor-build", [rustc, "--edition=2024", LAB / "extractor.rs",
                                                        "-o", binary, "-L", host_lib], env)
    if tools["build"]["outcome"] != "success":
        return tools["build"]["outcome"]
    capture["collector_sha256"] = file_digest(binary)
    env.update(DYLD_LIBRARY_PATH=str(host_lib), LD_LIBRARY_PATH=f"{host_lib}:{sysroot / 'lib'}")
    (attempt / "rustc-output").mkdir()
    tools["collect"] = invoke(attempt, "lab", [binary, "fixture.rs", *lab_options(args.target).split(),
                                               attempt / "rustc-output"], env)
    return tools["collect"]["outcome"]


def collect_octet(args, attempt, capture, env):
    require(args.octet_root is not None and args.runner is not None and args.standards is not None
            and args.nickel is not None, "Octet needs --octet-root, --runner, --standards and --nickel")
    workspace = attempt / "workspace"
    tools = capture["tools"]
    tools["source"] = invoke(attempt, "octet-rev", ["git", "-C", args.octet_root, "rev-parse", "HEAD"], env)
    if tools["source"]["outcome"] != "success":
        return tools["source"]["outcome"]
    capture["collector_revision"] = (attempt / "octet-rev.stdout").read_text().strip()
    require(capture["collector_revision"] == OCTET_SOURCE_REV, "no adapter for this Octet revision")
    for exe in (args.runner, args.nickel, args.standards):
        if not exe.is_file():
            capture["detail"] = f"required Octet executable is unavailable: {exe}"
            return "unavailable"
    capture["runner_sha256"] = file_digest(args.runner)
    template = args.octet_root / "templates"
    for name in ("octet-architecture.contracts.ncl", "octet-architecture-export-spec.ncl"):
        shutil.copyfile(template / name, workspace / name)
    policy = octet_policy.SOURCE.replace("@TARGET@", args.target)
    (workspace / "octet-architecture.ncl").write_text(policy)
    for name, cmd in [
        ("nickel-version", [args.nickel, "--version"]),
        ("policy", [args.nickel, "export", "--format", "json", "octet-architecture.ncl"]),
        ("export-spec", [args.nickel, "export", "--format", "json", "octet-architecture-export-spec.ncl"]),
    ]:
        tools[name] = invoke(attempt, name, cmd, env)
        if tools[name]["outcome"] != "success":
            return tools[name]["outcome"]
    shutil.copyfile(attempt / "policy.stdout", workspace / "octet-architecture.json")
    tools["manifest"] = invoke(attempt, "manifest", [args.standards, "nickel-export-manifest", "--spec",
        attempt / "export-spec.stdout", "--output", "octet-architecture.json", "--nickel-identity",
        (attempt / "nickel-version.stdout").read_text().strip(), "--manifest-out", "octet-architecture.manifest.json"], env)
    if tools["manifest"]["outcome"] != "success":
        return tools["manifest"]["outcome"]
    artifacts = attempt / "artifacts"
    tools["collect"] = invoke(attempt, "octet", [args.runner, "check", "--artifact-dir", artifacts,
                               "--workspace", "--", "--lib", "--target", args.target, "--no-default-features"], env)
    if (artifacts / "compiler-architecture-receipt.json").is_file():
        tools["verify"] = invoke(attempt, "octet-verify", [args.runner, "artifact", "verify", "--artifact-dir", artifacts], env)
    return tools["collect"]["outcome"]


def collect(args):
    attempt = args.attempt.resolve()
    require(re.fullmatch(r"[a-zA-Z0-9_-]+", args.target), "target must be a Rust target triple")
    workspace = attempt / "workspace"
    attempt.mkdir(parents=True)
    workspace.mkdir()
    for name, original in INPUTS.items():
        shutil.copyfile(original, workspace / name)
    capture = {"schema": CAPTURE, "producer": args.producer, "binding": scope(workspace, args.target), "tools": {}}
    env = {key: value for key, value in os.environ.items() if not key.startswith(("RUSTFLAGS", "RUSTC_", "CARGO_ENCODED_RUSTFLAGS"))}
    env.update(CARGO_INCREMENTAL="0", CARGO_TARGET_DIR=str(attempt / "cargo-target"))
    try:
        runner = collect_lab if args.producer == "lab" else collect_octet
        capture["outcome"] = runner(args, attempt, capture, env)
        require(scope(workspace, args.target) == capture["binding"], "collection changed fixture inputs")
    except (EvidenceError, OSError) as error:
        capture.update(outcome="incompatible-inputs", detail=str(error))
    capture["raw_files_sha256"] = evidence_files(attempt)
    save_json(attempt / "capture.json", capture)
    print(json.dumps({"attempt": str(attempt), "outcome": capture["outcome"], "detail": capture.get("detail")}))
    return 0 if capture["outcome"] == "success" else 1


def octet_records(attempt, target, report):
    root = attempt / "workspace" / ".octet" / "compiler-architecture"
    context = read_json(root / "collector-context.json")
    require(context["schema_version"] == "octet-compiler-architecture-collector-context/v3", "unsupported Octet context")
    require(len(context["selected_units"]) == 1, "expected one Octet lib unit")
    selected = context["selected_units"][0]
    unit = selected["unit"]
    for field, value in {"package_name": "fixture", "package_version": "0.1.0", "target_name": "fixture",
                         "target_kind": "lib", "source_path": "fixture.rs", "crate_types": ["rlib"],
                         "target_triple": target, "features": [], "default_features": False}.items():
        require(unit[field] == value, f"unexpected Octet unit {field}")
    require(selected["rustc_crate_name"] == "fixture" and selected["test_configuration"] is False,
            "unexpected Octet compiler target selection")
    for field in ("unit_id", "source_blake3", "toolchain_blake3", "collector_blake3", "policy_blake3", "invocation_blake3"):
        require(re.fullmatch(r"[0-9a-f]{64}", unit[field]), f"invalid Octet unit {field}")
    report["session"]["unit"] = unit
    found = sorted((root / "shards").glob("*.json"))
    unit_id = unit["unit_id"]
    report["shards"] = {"expected": [unit_id], "observed": [], "missing": []}
    if not found:
        report["shards"]["missing"] = [unit_id]
        report["outcome"] = "missing-shards"
        return {}, {}, {}
    require(len(found) == 1, "unexpected or duplicate Octet shard")
    shard = read_json(found[0])
    require(shard["schema_version"] == "octet-compiler-architecture-shard/v2", "unsupported Octet shard")
    require(shard["unit"] == unit, "shard unit differs from collector context")
    report["shards"]["observed"] = [unit_id]
    artifacts = attempt / "artifacts"
    coverage = read_json(artifacts / "compiler-architecture-coverage.json")
    receipt = read_json(artifacts / "compiler-architecture-receipt.json")
    ir = read_json(artifacts / "compiler-architecture-ir.json")
    require(coverage["schema_version"] == "octet-compiler-architecture-coverage/v1"
            and receipt["schema_version"] == "octet-compiler-architecture-receipt/v1"
            and ir["schema_version"] == "octet-compiler-architecture-ir/v2", "unsupported Octet artifact schema")
    require(receipt["coverage_id"] == coverage["coverage_id"] and receipt["architecture_ir_id"] == ir["architecture_ir_id"]
            and receipt["policy_blake3"] == ir["policy_blake3"], "Octet artifact links disagree")
    report["shards"]["collector_coverage"] = coverage
    require(coverage["expected_unit_ids"] == [unit_id] and coverage["observed_unit_ids"] == [unit_id]
            and all(not coverage[name] for name in ("missing_unit_ids", "unexpected_unit_ids", "duplicate_unit_ids", "invalid_shard_ids")),
            "Octet coverage does not match the one expected shard")
    require(ir["units"] == [unit], "Octet IR unit differs from shard")
    membership = ir["unit_memberships"]
    require(len(membership) == 1 and membership[0]["unit_id"] == unit_id, "Octet IR membership differs from shard")
    for name, id_field in (("facts", "fact_id"), ("unknowns", "unknown_id"), ("spans", "span_id")):
        require(projection.index(shard[name], id_field) == projection.index(ir[name], id_field), f"Octet IR {name} differ from shard")
        if name != "spans":
            require(sorted(membership[0][id_field + "s"]) == sorted(row[id_field] for row in shard[name]),
                    f"Octet IR {name} membership differs from shard")
    if any(status != "complete" for status in (receipt["status"], coverage["status"], shard["collection_status"])):
        report["outcome"] = "incomplete-collection"
        return {}, {}, {}
    require(report["session"]["tools"].get("verify", {}).get("outcome") == "success", "Octet artifact verification did not succeed")
    return projection.octet(shard, (attempt / "workspace" / "fixture.rs").read_bytes())


def evidence_files(attempt):
    paths = [*attempt.glob("*.stdout"), *attempt.glob("*.stderr"), attempt / "capture.json"]
    for root in (attempt / "workspace" / ".octet" / "compiler-architecture", attempt / "artifacts"):
        paths.extend(root.glob("*.json"))
        paths.extend((root / "shards").glob("*.json"))
    paths.extend((attempt / "workspace").glob("octet-architecture*"))
    return {str(path.relative_to(attempt)): file_digest(path) for path in sorted(paths) if path.is_file()}


def evaluate(attempt, wanted, fixture_control):
    attempt = attempt.resolve()
    report = {"attempt": str(attempt), "raw_files_sha256": {}, "outcome": "invalid-evidence", "session": {}}
    values, states = {}, {}
    try:
        report["raw_files_sha256"] = evidence_files(attempt)
        session = report["session"] = read_json(attempt / "capture.json")
        require(session["schema"] == CAPTURE, "unsupported capture schema")
        producer, outcome = session["producer"], session["outcome"]
        require(producer in ("lab", "octet"), "unsupported collector")
        require(outcome in ("success", "unavailable", "failed", "timeout", "incompatible-inputs"), "unsupported collector outcome")
        report["mapping"] = projection.LAB_MAPPING if producer == "lab" else projection.OCTET_MAPPING
        report["outcome"] = outcome
        try:
            target = session["binding"]["target"]
            require(session["binding"] == scope(attempt / "workspace", target), "fixture input binding differs")
        except (EvidenceError, OSError) as error:
            report.update(outcome="incompatible-inputs", detail=str(error))
        else:
            if not (fixture_control or session.get("fixture_control") is True):
                sealed = session["raw_files_sha256"]
                require(isinstance(sealed, dict), "invalid raw file manifest")
                observed = {key: value for key, value in report["raw_files_sha256"].items() if key != "capture.json"}
                changed = sorted(key for key, value in observed.items() if sealed.get(key) != value)
                require(not changed, f"raw files differ from the collection: {changed}")
                missing = sorted(sealed.keys() - observed.keys())
                shard_paths = {"lab.stdout"} if producer == "lab" else {
                    path for path in missing if path.startswith("workspace/.octet/compiler-architecture/shards/")}
                require(not set(missing) - shard_paths, f"missing non-shard evidence: {missing}")
            if producer == "lab" and outcome == "success":
                require(session["extractor_sha256"] == EXTRACTOR_SHA256, "unsupported Lab collector digest")
                require(session["tools"]["collect"]["outcome"] == "success", "Lab collection did not succeed")
                require(re.fullmatch(r"[0-9a-f]{40}", session["compiler_commit"]), "invalid rustc commit")
                require(re.fullmatch(r"[0-9a-f]{64}", session["collector_sha256"]), "invalid collector identity")
                require(session["sysroot"]["target_rlibs"], "no target sysroot identity")
                record = read_json(attempt / "lab.stdout")
                report["mir_phase"] = record["mir_phase"]
                report["shards"] = {"expected": ["fixture"], "observed": ["fixture"], "missing": []}
                if record["mir_phase"] == wanted["mir_phase"]:
                    values, states, report["supplemental"] = projection.lab(record, wanted, lab_options(target))
                else:
                    report.update(outcome="incompatible-inputs", detail="Lab MIR phase differs from inventory")
            if producer == "octet" and (outcome == "success" or (outcome == "failed" and
                    (attempt / "workspace/.octet/compiler-architecture/collector-context.json").is_file())):
                require(session["collector_revision"] == OCTET_SOURCE_REV, "unsupported Octet collector revision")
                report["mir_phase"] = None
                report["observation_phase"] = "typed-hir"
                values, states, report["supplemental"] = octet_records(attempt, target, report)
                if report["outcome"] == "success":
                    report.update(outcome="incompatible-inputs", detail="Octet architecture calls are not optimized MIR calls")
                    states.update({key: "unsupported" for key in wanted["facts"] if not key.startswith("definition:")})
    except FileNotFoundError as error:
        report.update(outcome="missing-shards" if error.filename == str(attempt / "lab.stdout") else "invalid-evidence",
                      detail=f"missing {Path(error.filename).name}")
        if report["outcome"] == "missing-shards":
            report["shards"] = {"expected": ["fixture"], "observed": [], "missing": ["fixture"]}
    except (EvidenceError, OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError) as error:
        report.update(outcome="invalid-evidence", detail=str(error))
    report["facts"] = {key: {"state": "observed", "value": values[key]} if key in values else
                       {"state": states.get(key, "missing" if report["outcome"] == "success" else "not-assessed")}
                       for key in sorted(wanted["facts"])}
    report["coverage"] = {"expected": len(wanted["facts"]), **{state: sum(observation["state"] == state
                          for observation in report["facts"].values()) for state in
                          ("observed", "missing", "opaque", "unsupported", "not-assessed")}}
    return report


def compare(baseline, candidate, fixture_control=False):
    wanted = inventory()
    sides = {role: evaluate(path, wanted, fixture_control)
             for role, path in (("baseline", baseline), ("candidate", candidate))}
    sessions = [side["session"] for side in sides.values()]
    bindings = [session.get("binding") for session in sessions]
    phases = [side.get("mir_phase") for side in sides.values()]
    comparable = all(side["outcome"] == "success" for side in sides.values())
    problems = []
    if all(bindings) and bindings[0] != bindings[1]:
        problems.append("incompatible fixture input bindings")
    if all(phases) and phases[0] != phases[1]:
        problems.append("incompatible MIR phases")
    if comparable and sessions[0].get("compiler_commit") == sessions[1].get("compiler_commit"):
        problems.append("baseline and candidate must use distinct rustc commits")
    comparable &= not problems
    differences = []
    for key, expected in sorted(wanted["facts"].items()):
        observations = {role: side["facts"][key] for role, side in sides.items()}
        if any(observation != {"state": "observed", "value": expected} for observation in observations.values()):
            differences.append({"key": key, "expected": expected, **observations,
                                "cross_revision_difference": comparable and observations["baseline"] != observations["candidate"]})
    fixture_control |= any(session.get("fixture_control") is True for session in sessions)
    agrees = comparable and not differences
    return {"schema": "octet-facts-comparison/v1", "comparison_only": True, "fixture_control": fixture_control,
            "qualified": agrees and not fixture_control, "agrees_with_inventory": agrees,
            "problems": problems, "differences": differences, **sides}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    capture = sub.add_parser("collect", help="collect into a new attempt directory")
    capture.add_argument("producer", choices=("lab", "octet"))
    capture.add_argument("attempt", type=Path)
    capture.add_argument("--target", required=True)
    capture.add_argument("--rustc-commit")
    for name in ("rustc", "octet-root", "runner", "standards", "nickel"):
        capture.add_argument(f"--{name}", type=lambda text: Path(text).resolve())
    check = sub.add_parser("compare", help="compare two retained attempts without changing the inputs")
    check.add_argument("baseline", type=Path)
    check.add_argument("candidate", type=Path)
    check.add_argument("--fixture-control", action="store_true", help="label copied or synthetic control inputs as non-qualifying")
    args = parser.parse_args()
    try:
        if args.command == "collect":
            return collect(args)
        report = compare(args.baseline, args.candidate, args.fixture_control)
        print(json.dumps(report, indent=2, sort_keys=True))
        return 0 if report["qualified"] else 1
    except (EvidenceError, OSError) as error:
        print(str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

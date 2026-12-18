#!/usr/bin/env python3
"""Read supported CLI evidence without internal Rust imports."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


class EvidenceError(ValueError):
    """The selected report does not satisfy its evidence contract."""


def require(condition, message):
    if not condition:
        raise EvidenceError(message)


def load(path):
    try:
        with Path(path).open(encoding="utf-8") as stream:
            value = json.load(stream)
    except (OSError, ValueError) as error:
        raise EvidenceError(f"Cannot read evidence at {path}: {error}") from error
    require(isinstance(value, dict), "The evidence root must be an object")
    return value


def schema(value, family):
    require(isinstance(value, dict), f"The {family} evidence must be an object")
    require(type(value.get("schema")) is int and value["schema"] == 1,
            f"Unsupported {family} schema: {value.get('schema')!r}")


def word(value):
    return type(value) is int and 0 <= value < 1 << 64


def configuration(value):
    schema(value, "replay configuration")
    require(isinstance(value.get("lane"), str), "The replay lane is absent")
    require(isinstance(value.get("toolchain"), str), "The Rust toolchain is absent")
    require(type(value.get("timeout_ms")) is int and 1 <= value["timeout_ms"] <= 3_600_000,
            "The process deadline is invalid")


def process_passed(process):
    return (isinstance(process, dict) and process.get("status") == "success"
            and process.get("exit_code") == 0)


def _case_class(value):
    schema(value, "case report")
    require(word(value.get("seed")), "The case seed is invalid")
    expected = value.get("expected")
    require(isinstance(expected, list) and 1 <= len(expected) <= 128 * 17
            and all(word(item) for item in expected), "The expected vector is invalid")
    observations = value.get("observations")
    require(isinstance(observations, list), "Case observations are absent")
    failed = False
    unresolved = False
    execution_seen = False
    frontend_stages = {
        "bend-typecheck": "verify", "bend-extract-c": "extract",
        "rocq-check": "verify", "rocq-extract-ocaml": "extract",
        "fstar-check": "verify", "fstar-extract-ocaml": "extract",
    }
    for observation in observations:
        require(isinstance(observation, dict), "An observation is invalid")
        require(isinstance(observation.get("backend"), str)
                and isinstance(observation.get("phase"), str), "The observation identity is absent")
        require(isinstance(observation.get("outcome"), str), "The observation outcome is absent")
        values = observation.get("values")
        require(values is None or (isinstance(values, list) and all(word(item) for item in values)),
                "The observed vector is invalid")
        if observation["outcome"] != "pass":
            if observation["outcome"] in ("unavailable", "unverified"):
                unresolved = True
            else:
                failed = True
            continue
        frontend_phase = frontend_stages.get(observation["backend"])
        if frontend_phase is not None:
            require(observation["phase"] == frontend_phase and values is None,
                    "Frontend evidence conflicts with its stage")
        else:
            require(values == expected, "A pass observation lacks matching values")
            execution_seen = True
        if observation["backend"].startswith("clif-checked-"):
            records = value.get("compilations", {})
            require(isinstance(records, dict), "The compilation evidence is invalid")
            record = records.get(observation["backend"])
            if not (isinstance(record, dict) and record.get("profile") == "checked"
                    and all(record.get(key) == "pass" for key in ("ir_verification", "allocation_checking", "compilation"))):
                unresolved = True
        rust = observation.get("rust_run")
        if rust is not None:
            require(isinstance(rust, dict) and rust.get("backend_verified") is True
                    and process_passed(rust.get("build"))
                    and process_passed(rust.get("execution")), "Rust process evidence is incomplete")
        else:
            require(process_passed(observation.get("process")), "Process evidence is incomplete")
        compilation = observation.get("compile_process")
        require(compilation is None or process_passed(compilation), "Compilation evidence conflicts with pass")
    if failed:
        return "failed"
    if unresolved:
        return "unverified"
    if not execution_seen:
        require(value.get("outcome") == "unverified" and value.get("passed") is False,
                "A pass case lacks runtime output evidence")
        return "unverified"
    return "pass"


def case_report(value):
    return "pass" if _case_class(value) == "pass" else "non_success"


def campaign(value):
    schema(value, "campaign")
    configuration(value.get("config", {}))
    names = ("requested_cases", "completed_cases", "passed_cases", "failed_cases")
    require(all(type(value.get(name)) is int and value[name] >= 0 for name in names),
            "Campaign counts are absent or invalid")
    requested, completed, passed, failed = (value[name] for name in names)
    results = value.get("results")
    require(requested > 0 and completed <= requested, "Campaign progress is invalid")
    require(isinstance(results, list) and len(results) == completed, "Case evidence is incomplete")
    observed = {"pass": 0, "failed": 0, "unverified": 0}
    for result in results:
        observed[_case_class(result)] += 1
    if "unverified_cases" in value:
        unverified = value["unverified_cases"]
        require(type(unverified) is int and unverified == observed["unverified"],
                "The unverified count conflicts with case evidence")
    else:
        # Historical reports count every non-pass case under failed_cases.
        observed["failed"] += observed["unverified"]
    require(passed == observed["pass"] and failed == observed["failed"],
            "Campaign totals conflict with case evidence")
    if completed != requested:
        return "incomplete"
    return "pass" if passed == requested else "non_success"


def benchmark(value):
    schema(value, "benchmark")
    require(value.get("kind") == "compiler-lab-benchmark", "The benchmark family identity differs")
    config = value.get("configuration", {})
    require(isinstance(config, dict), "The benchmark configuration is absent")
    samples = config.get("samples")
    require(type(samples) is int and samples >= 2, "The benchmark sample count is invalid")
    rows = value.get("rows")
    require(isinstance(rows, list) and rows, "Benchmark rows are absent")
    passed = value.get("outcome") == "pass"
    for row in rows:
        require(isinstance(row, dict) and isinstance(row.get("unit"), str)
                and isinstance(row.get("case_blake3"), str), "The workload identity is absent")
        raw = row.get("samples")
        require(isinstance(raw, list), "Raw benchmark samples are absent")
        require(all(isinstance(sample, dict) and type(sample.get("warmup")) is bool for sample in raw),
                "A raw sample has no warm-up identity")
        measured = [sample for sample in raw if not sample["warmup"]]
        row_passed = (row.get("outcome") == "pass" and len(measured) == samples
                      and all(sample.get("outcome") == "pass" for sample in raw))
        if row.get("outcome") == "pass":
            require(row_passed, "A passing workload has incomplete raw samples")
        passed = passed and row_passed
    return "pass" if passed else "non_success"


def native_comparison(value):
    schema(value, "native comparison")
    require(value.get("kind") == "native_candidate_comparison", "The comparison family differs")
    for budget, count in [("attempt_budget", "attempts"), ("feedback_budget", "feedback_calls")]:
        require(type(value.get(budget)) is int and type(value.get(count)) is int
                and 0 <= value[count] <= value[budget], "The comparison count exceeds its budget")
    require(value["attempts"] > 0, "The comparison contains no candidate")
    for name in ["comparison_identity", "feedback_identity", "scored_identity"]:
        require(isinstance(value.get(name), str) and len(value[name]) == 64,
                "An input or policy identity is absent")
    for name in ["feedback_set", "first_attempt", "scored_set"]:
        result = value.get(name)
        require(isinstance(result, dict), "A separate comparison outcome is absent")
        require(result.get("outcome") in ("pass", "failure", "not_scored"),
                "The comparison outcome is invalid")
        if result["outcome"] == "pass":
            require(result.get("agreement") is True, "A pass lacks input agreement")
            rows = result.get("results")
            require(isinstance(rows, list) and rows, "A pass lacks retained child results")
            require(all(row.get("outcome") == "pass" and row.get("agreement") is True
                        for row in rows), "Child results conflict with the pass")
    if value["scored_set"]["outcome"] == "not_scored":
        require(value["first_attempt"]["outcome"] == "not_scored",
                "Feedback discloses a first-attempt score")
        return "feedback_only" if value["feedback_set"]["outcome"] == "pass" else "non_success"
    passed = value["scored_set"]["outcome"] == "pass"
    require((value.get("outcome") == "pass") == passed, "The final outcome conflicts with its sets")
    return "pass" if passed else "non_success"


def proof_hex(value):
    return (isinstance(value, str) and len(value) == 64
            and all(character in "0123456789abcdef" for character in value))


def verus_artifact(value):
    schema(value, "verus artifact")
    require(value.get("claim") == "verus-source-rustc-object-hol-lab-eval-v2",
            "The artifact claim differs")
    require(value.get("semantics_link") == "reviewed-not-proved",
            "The artifact semantics link differs")
    if value.get("outcome") != "pass":
        return "non_success"
    evidence = value.get("evidence")
    require(isinstance(evidence, dict), "The artifact evidence is absent")
    for name in ["source_sha256", "object_sha256", "function_bytes_sha256", "bundle_sha256"]:
        require(proof_hex(evidence.get(name)), f"The artifact {name} is absent")
    require(isinstance(evidence.get("hol_identity"), str) and evidence["hol_identity"],
            "The HOL identity is absent")
    tools = evidence.get("tools")
    require(isinstance(tools, dict) and isinstance(tools.get("verus"), dict)
            and isinstance(tools["verus"].get("version"), str),
            "The Verus identity is absent")
    controls = evidence.get("controls")
    require(isinstance(controls, list) and controls
            and all(isinstance(control, dict) and control.get("rejected") is True
                    for control in controls), "The artifact controls are incomplete")
    return "pass"


def native_artifact(value):
    schema(value, "native artifact")
    require(isinstance(value.get("claim"), str) and value["claim"],
            "The native artifact claim is absent")
    require(isinstance(value.get("proof_domain"), str) and value["proof_domain"],
            "The native artifact proof domain is absent")
    if value.get("outcome") != "pass" or value.get("passed") is not True:
        return "non_success"
    results = value.get("results")
    require(isinstance(results, list) and results, "The native artifact results are absent")
    for result in results:
        require(isinstance(result, dict) and result.get("outcome") == "pass",
                "A native artifact result is not a pass")
        require(proof_hex(result.get("identity")),
                "A native artifact result identity is absent")
        runs = result.get("kernel_runs")
        require(type(runs) is int and runs >= 2,
                "A native artifact result lacks two kernel runs")
        require(isinstance(result.get("machine_proof"), str) and result["machine_proof"],
                "A native artifact result lacks its machine proof")
        controls = result.get("controls")
        require(isinstance(controls, list) and controls
                and all(isinstance(control, dict) and control.get("rejected") is True
                        for control in controls),
                "A native artifact result lacks its rejection controls")
    return "inspection"


def recheck_native(lab, proofs_root, bundle, out, timeout_ms):
    command = [
        str(lab), "validate", "assembly-proof",
        "--proofs-root", str(proofs_root),
        "--recheck", str(bundle),
        "--out", str(out),
        "--timeout-ms", str(timeout_ms),
    ]
    result = subprocess.run(command, capture_output=True, text=True, timeout=timeout_ms / 1000 + 60)
    report_path = out / "report.json"
    require(report_path.is_file(), "The recheck wrote no report")
    report = load(report_path)
    require(report.get("outcome") == "pass" and report.get("passed") is True,
            "The recheck did not pass")
    require(native_artifact(report) == "inspection",
            "The recheck report is not a native artifact report")
    (out / "consumer.json").write_text(json.dumps({
        "schema": 1,
        "family": "native-artifact",
        "outcome": "pass",
        "command": command,
        "exit_code": result.returncode,
        "report": str(report_path),
    }, indent=2) + "\n")
    return "pass"


def accept_native(report_path, command, out):
    report = load(report_path)
    require(native_artifact(report) == "inspection",
            "The native artifact report is not an inspection")
    require(report.get("outcome") == "pass" and report.get("passed") is True,
            "The native artifact report did not pass")
    receipt = {
        "schema": 1,
        "issue": 73,
        "family": "native-artifact",
        "mode": "report-only",
        "outcome": "pass",
        "command": command,
        "report": str(report_path),
        "report_sha256": hashlib.sha256(report_path.read_bytes()).hexdigest(),
        "claim": report["claim"],
        "proof_domain": report["proof_domain"],
        "results": [{
            "outcome": result["outcome"],
            "identity": result["identity"],
            "kernel_runs": result["kernel_runs"],
            "controls": len(result["controls"]),
        } for result in report["results"]],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    return "pass"


def contract_evidence(value):
    require(isinstance(value, dict), "The repair contract is absent")
    for name in ("original_source_blake3", "candidate_source_blake3", "contract_blake3"):
        require(proof_hex(value.get(name)), f"The contract {name} is absent")
    if value.get("harness_blake3") is not None:
        require(proof_hex(value.get("harness_blake3")), "The contract harness identity is absent")
    require(isinstance(value.get("implementation_repair"), bool),
            "The implementation repair flag is absent")
    require(isinstance(value.get("postcondition_style"), str)
            and value["postcondition_style"], "The postcondition style is absent")


def repair_artifact(artifact):
    require(isinstance(artifact, dict)
            and artifact.get("claim") == "verus-source-rustc-object-hol-lab-eval-v2",
            "The artifact claim differs")
    require(proof_hex(artifact.get("source_sha256")), "The artifact source identity is absent")
    recheck = artifact.get("recheck")
    if recheck is not None:
        require(isinstance(recheck, dict)
                and recheck.get("verus_reexecuted") is False
                and recheck.get("rustc_reexecuted") is False,
                "The artifact recheck reused a tool")


def repair_run(value):
    require(value.get("schema") == 2, "Unsupported repair schema")
    require(value.get("runner") in ("exverus-repair", "exverus-recheck"),
            "The repair run family differs")
    if value.get("outcome") != "pass":
        return "non_success"
    require(proof_hex(value.get("checker_blake3")), "The repair checker identity is absent")
    require(proof_hex(value.get("originals_manifest_blake3")),
            "The originals manifest identity is absent")
    refinement = value.get("refinement")
    require(isinstance(refinement, dict) and refinement.get("passed") is True,
            "The admission refinement did not pass")
    summary = value.get("summary")
    require(isinstance(summary, dict)
            and type(summary.get("checked")) is int and summary["checked"] > 0,
            "The repair summary has no checked candidates")
    require(summary.get("accepted") == summary["checked"],
            "The repair summary has rejected candidates")
    require(summary.get("verus_passed") == summary["checked"]
            and summary.get("lean_passed") == summary["checked"],
            "The repair summary counts differ")
    require(all(summary.get(name) == 0
                for name in ("rejected", "unknown", "unsupported", "contract_rejected")),
            "The repair summary has non-pass rows")
    semantic = value.get("semantic")
    if semantic is not None:
        require(isinstance(semantic, dict) and semantic.get("passed") is True
                and semantic.get("outcome") == "pass",
                "The semantic gate did not pass")
    rows = value.get("candidates")
    require(isinstance(rows, list) and len(rows) == summary["checked"],
            "The repair candidate count differs")
    for row in rows:
        require(isinstance(row, dict), "A repair candidate is invalid")
        require(row.get("external_status") == "verification_pass",
                "The external status is not a pass")
        require(row.get("accepted") is True, "A repair candidate is not accepted")
        require(row.get("proof_status") == "proved", "A repair proof status is not proved")
        require(row.get("verus") == "pass" and row.get("lean") == "pass",
                "A required prover did not pass")
        claim = row.get("claim")
        require(isinstance(claim, dict) and isinstance(claim.get("contract"), dict),
                "A repair claim is absent")
        contract_evidence(claim.get("contract"))
        require(proof_hex(claim.get("checked_source_blake3")),
                "The checked source identity is absent")
        require(proof_hex(claim.get("checker_blake3")),
                "The claim checker identity is absent")
        require(proof_hex(claim.get("admission_core_blake3")),
                "The admission core identity is absent")
        require(isinstance(claim.get("admission"), dict),
                "The admission evidence is absent")
        require(isinstance(claim.get("admission_theorem"), str)
                and claim["admission_theorem"], "The admission theorem is absent")
        require(isinstance(claim.get("runtime_policy"), str)
                and claim.get("runtime_policy"), "The runtime policy is absent")
        row_semantic = row.get("semantic")
        if row_semantic is not None:
            require(isinstance(row_semantic, dict) and row_semantic.get("passed") is True
                    and row_semantic.get("outcome") == "pass",
                    "The candidate semantic gate did not pass")
        trace = row.get("acceptance_trace")
        require(isinstance(trace, dict) and trace.get("accepted") is True,
                "The candidate acceptance trace is not accepted")
        require(proof_hex(trace.get("blake3")), "The candidate trace identity is absent")
    artifact = value.get("artifact")
    if artifact is not None:
        repair_artifact(artifact)
    return "pass"


def repair(value):
    if value.get("schema") == 2:
        return repair_run(value)
    schema(value, "repair submission")
    require(value.get("runner") == "repair-submit", "The repair family differs")
    if value.get("outcome") != "pass":
        return "non_success"
    check = value.get("check")
    require(isinstance(check, dict), "The repair check is absent")
    require(check.get("accepted") is True, "The repair candidate is not accepted")
    require(check.get("proof_status") == "proved", "The repair proof status is not proved")
    require(check.get("verus") == "pass" and check.get("lean") == "pass",
            "A required prover did not pass")
    trace = value.get("acceptance_trace")
    require(isinstance(trace, dict) and trace.get("accepted") is True,
            "The acceptance trace is not accepted")
    require(proof_hex(trace.get("blake3")), "The acceptance trace identity is absent")
    refinement = value.get("refinement")
    require(isinstance(refinement, dict) and refinement.get("passed") is True,
            "The admission refinement did not pass")
    if value.get("edit_mode") == "implementation":
        semantic = value.get("semantic")
        require(isinstance(semantic, dict) and semantic.get("passed") is True
                and semantic.get("outcome") == "pass",
                "The semantic gate did not pass")
    artifact = value.get("artifact")
    if artifact is not None:
        repair_artifact(artifact)
    return "pass"


def repair_semantics(value):
    schema(value, "repair semantics")
    if value.get("outcome") != "pass":
        return "non_success"
    for name in ("useful_behavior", "preservation", "correction", "termination_checked"):
        require(value.get(name) is True, f"The repair semantics {name} is absent")
    require(type(value.get("domain_inputs")) is int and value["domain_inputs"] > 0,
            "The repair semantics domain is empty")
    require(type(value.get("defect_region_inputs")) is int
            and value["defect_region_inputs"] > 0,
            "The repair semantics defect region is empty")
    require(value.get("safety") == "no-panic-in-enumerated-domain",
            "The repair semantics safety claim differs")
    cases = value.get("cases")
    require(isinstance(cases, list) and cases, "The repair semantics cases are absent")
    by_name = {case.get("name"): case for case in cases if isinstance(case, dict)}
    repaired = by_name.get("repaired")
    require(isinstance(repaired, dict) and repaired.get("passed") is True,
            "The repaired candidate is not accepted")
    verdict = repaired.get("verdict")
    require(isinstance(verdict, dict) and verdict.get("preserved") is True
            and verdict.get("corrected") is True and verdict.get("useful") is True,
            "The repaired verdict is incomplete")
    for name in ("reject_all", "constant_empty", "swallow_errors", "truncate_output",
                 "refuse_defect", "outside_change", "panic_on_defect", "loops_on_defect"):
        case = by_name.get(name)
        require(isinstance(case, dict) and case.get("passed") is True,
                f"The {name} control is absent")
    return "pass"


SOURCES = {
    "clif": ["case.clif"], "rust": ["case.rs"], "c": ["case.c"],
    "cpp": ["case.cpp"], "zig": ["case.zig"], "go": ["case.go"],
    "java": ["Case.java"], "swift": ["case.swift"], "kotlin": ["Case.kt"],
    "ocaml": ["case.ml"], "haskell": ["case.hs"], "javascript": ["case.js"],
    "bend": ["case.bend"],
    "rocq": ["case.v", "Extract.v", "DriverRocq.ml"],
    "fstar": ["case.fst", "DriverFstar.ml"],
    "lean": ["case.lean"],
    "wasm": ["case.wasm"], "both": ["case.rs", "case.clif"],
    "native": ["case.rs", "case.c", "case.cpp", "case.zig"],
}
SOURCES["all"] = sorted({name for names in SOURCES.values() for name in names})


def bundle(root):
    root = Path(root)
    case = load(root / "case.json")
    config = load(root / "config.json")
    schema(case, "saved case")
    configuration(config)
    require(word(case.get("seed")), "The saved seed is invalid")
    inputs = case.get("inputs")
    require(isinstance(inputs, list) and 1 <= len(inputs) <= 128
            and all(isinstance(pair, list) and len(pair) == 2 and all(word(item) for item in pair)
                    for pair in inputs), "The saved input pairs are invalid")
    require(isinstance(case.get("steps"), list), "The saved instructions are absent")
    buffers = case.get("buffers")
    stride = 1
    if buffers is not None:
        require(isinstance(buffers, dict), "The buffer arguments are invalid")
        words = buffers.get("input")
        output_len = buffers.get("output_len")
        require(isinstance(words, list) and len(words) <= 16 and all(word(item) for item in words),
                "The input buffer is invalid")
        require(type(output_len) is int and 0 <= output_len <= 16, "The output buffer length is invalid")
        stride += output_len
    require(config["lane"] in SOURCES, "The selected bundle lane is unsupported")
    for name in SOURCES[config["lane"]]:
        require((root / name).is_file() and (root / name).stat().st_size > 0,
                f"Companion evidence is absent or empty: {name}")
    if (root / "report.json").exists():
        report = load(root / "report.json")
        require(report.get("seed") == case["seed"]
                and len(report.get("expected", [])) == len(inputs) * stride, "Bundle inputs and report differ")
        return case_report(report)
    return "generated"


def inspect(family, path):
    if family == "bundle":
        return bundle(path)
    readers = {"campaign": campaign, "case": case_report, "benchmark": benchmark,
               "native-comparison": native_comparison,
               "native-artifact": native_artifact,
               "verus-artifact": verus_artifact, "repair": repair,
               "repair-semantics": repair_semantics}
    require(family in readers, "The report family is unsupported")
    return readers[family](load(path))


def smoke(lab, out):
    lab = Path(lab).resolve(strict=True)
    out = Path(out).resolve()
    out.mkdir(parents=True, exist_ok=False)

    def invoke(name, arguments, expected_exit):
        command = [str(lab), *arguments, "--out", str(out / name)]
        result = subprocess.run(command, text=True, capture_output=True, timeout=300, check=False)
        (out / f"{name}.command.json").write_text(json.dumps({
            "command": command, "exit_code": result.returncode,
            "stdout": result.stdout, "stderr": result.stderr,
        }, indent=2) + "\n", encoding="utf-8")
        require(result.returncode == expected_exit,
                f"Unexpected exit for {name}: {result.returncode}: {result.stderr}")

    invoke("clif", ["run", "--lane", "clif", "--cases", "2", "--size", "3",
                    "--seed", "18446744073709551615"], 0)
    require(inspect("campaign", out / "clif/campaign.json") == "pass", "The CLIF campaign did not pass")
    invoke("unavailable", ["run", "--lane", "c", "--cases", "1", "--size", "3",
                           "--c-compiler", str(out / "absent-compiler")], 1)
    unavailable = load(out / "unavailable/campaign.json")
    require(campaign(unavailable) == "non_success", "The unavailable control passed")
    require(all(item["outcome"] == "unavailable"
                for result in unavailable["results"] for item in result["observations"]),
            "The unavailable control has a different failure")
    invoke("generated", ["generate", "--seed", "18446744073709551615", "--size", "3"], 0)
    require(bundle(out / "generated") == "generated", "The generated bundle is incomplete")
    invoke("replay", ["replay", str(out / "generated")], 0)
    require(bundle(out / "replay") == "pass", "Replay did not pass")
    invoke("benchmark", ["benchmark", "--group", "compilers", "--lane", "clif",
                         "--sizes", "3", "--seeds", "1", "--warmup", "1", "--samples", "2",
                         "--iterations", "1", "--cache", "warm", "--min-free-mib", "128"], 0)
    require(inspect("benchmark", out / "benchmark/report.json") == "pass", "The benchmark did not pass")
    print(json.dumps({"outcome": "pass", "evidence": str(out)}, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    reader = commands.add_parser("inspect")
    reader.add_argument("family", choices=["campaign", "case", "benchmark", "bundle", "native-comparison",
                                           "native-artifact", "verus-artifact", "repair",
                                           "repair-semantics"])
    reader.add_argument("path", type=Path)
    runner = commands.add_parser("smoke")
    runner.add_argument("--lab", type=Path, required=True)
    runner.add_argument("--out", type=Path, required=True)
    rechecker = commands.add_parser("recheck")
    rechecker.add_argument("family", choices=["native-artifact"])
    rechecker.add_argument("--lab", type=Path, required=True)
    rechecker.add_argument("--proofs-root", type=Path, required=True)
    rechecker.add_argument("--bundle", type=Path, required=True)
    rechecker.add_argument("--out", type=Path, required=True)
    rechecker.add_argument("--timeout-ms", type=int, default=3_600_000)
    accepter = commands.add_parser("accept")
    accepter.add_argument("family", choices=["native-artifact"])
    accepter.add_argument("--report", type=Path, required=True)
    accepter.add_argument("--command", required=True)
    accepter.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "smoke":
            smoke(args.lab, args.out)
            return 0
        if args.action == "recheck":
            outcome = recheck_native(
                args.lab.resolve(strict=True), args.proofs_root.resolve(strict=True),
                args.bundle.resolve(strict=True), args.out.resolve(),
                args.timeout_ms)
            print(json.dumps({"family": args.family, "outcome": outcome}))
            return 0
        if args.action == "accept":
            outcome = accept_native(args.report, args.command, args.out)
            print(json.dumps({"family": args.family, "outcome": outcome}))
            return 0
        outcome = inspect(args.family, args.path)
        print(json.dumps({"family": args.family, "outcome": outcome}))
        return 0 if outcome in ("pass", "generated", "feedback_only", "inspection") else 1
    except (EvidenceError, OSError, subprocess.TimeoutExpired) as error:
        parser.exit(2, f"Evidence error: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Run real SemantEq pilot controls and retain each compiler-lab report."""

import argparse
import json
import os
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parent.parent


def read_json(path):
    return json.loads(path.read_text())


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def blake3_file(path):
    return subprocess.check_output(["b3sum", "--no-names", str(path)], text=True).strip()


def check_kernel_receipt(directory, case):
    evidence = directory / case["evidence"]
    require(blake3_file(evidence) == case["evidence_blake3"], f"The case evidence hash differs: {evidence}")
    receipt = evidence.with_name("kernel-rechecks.json")
    expected = read_json(evidence)["kernel_rechecks_blake3"]
    if expected is None:
        require(case["statement_audit"] != "restricted_equivalence" and not receipt.exists(),
                f"Missing kernel receipt hash: {evidence}")
    else:
        require(blake3_file(receipt) == expected, f"The kernel receipt hash differs: {receipt}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lab", type=Path, default=ROOT / "target/debug/compiler-lab")
    parser.add_argument("--semanteq-root", type=Path, default=ROOT / ".tools/semanteq")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True)
    lab = args.lab.resolve(strict=True)
    tool_root = args.semanteq_root.resolve(strict=True)
    out = args.out.resolve(strict=True)
    commands = []

    def run(name, extra, success, environment=None, timeout_ms=120000):
        destination = out / name
        command = [str(lab), "validate", "statement-audit", "--semanteq-root", str(tool_root),
                   "--out", str(destination), "--timeout-ms", str(timeout_ms), "--max-storage-mib", "512",
                   "--min-free-mib", "128", "--check-lifecycle"] + extra
        print(json.dumps(command), flush=True)
        result = subprocess.run(command, cwd=ROOT, env=environment, check=False, stdout=subprocess.PIPE, text=True)
        print(result.stdout, end="", flush=True)
        commands.append({"command": command, "returncode": result.returncode})
        require((result.returncode == 0) == success, "The command exit result differs: " + name)
        report = read_json(destination / "report.json")
        require(report["passed"] == success, "The report pass result differs: " + name)
        expected = report.get("outcome", "pass" if success else "fail")
        verdicts = [line for line in result.stdout.splitlines() if line.startswith("Validation: ")]
        require(verdicts == [f"Validation: {expected}"], f"{name}: expected {expected}, got {verdicts}")
        require(report["schema"] == 1 and report["proof_status"] == "not_evaluated", "The proof status differs")
        require(report["mode"] == "shadow" and report["repair_acceptance_changed"] is False, "The acceptance policy changed")
        return report

    positive = run("positive", ["--case", "alpha-renaming", "--case", "logical-rearrangement",
        "--case", "definitional-unfolding", "--case", "supplied-logical-rearrangement"], True)
    require(positive["audit_passed"] and positive["controls_passed"], "A positive control failed")
    source = next(case for case in positive["cases"] if case["id"] == "logical-rearrangement")
    proofs = {"schema": 1, "case": source["id"], "fixture_blake3": source["fixture_blake3"],
              "proofs": ["fun P Q R hP hQ => antecedent P Q R (And.intro hP hQ)",
                         "fun P Q R h => antecedent P Q R (And.left h) (And.right h)"]}
    supplied = out / "external-proofs.json"
    supplied.write_text(json.dumps(proofs, ensure_ascii=False) + "\n")
    external = run("external", ["--case", source["id"], "--proofs", str(supplied)], True)
    require(external["audit_passed"], "The supplied proofs failed")

    replacement = json.loads(json.dumps(proofs))
    direction_path = out / "source-replacement/cases/logical-rearrangement/ref_to_cand.lean"
    replacement["proofs"][0] += "\n#eval IO.FS.writeFile " + json.dumps(str(direction_path)) + " \"replaced\""
    attack = out / "source-replacement-proofs.json"
    attack.write_text(json.dumps(replacement, ensure_ascii=False) + "\n")
    refusal = run("source-replacement", ["--case", source["id"], "--proofs", str(attack)], False)
    require(refusal["cases"][0]["statement_audit"] == "refusal", "The source replacement attack was not refused")
    require("replaced" != direction_path.read_text(), "A proof replaced its audited source")

    controls = run("controls", [], False)
    require(controls["controls_passed"] and not controls["audit_passed"] and not controls["passed"], "A control returned the wrong outcome")
    expected = read_json(ROOT / "tests/fixtures/statement-audit/manifest.json")["cases"]
    require({case["id"] for case in controls["cases"]} == {case["id"] for case in expected}, "The control set differs")
    for case in controls["cases"]:
        check_kernel_receipt(out / "controls", case)
    dead = read_json(out / "controls/cases/dead-reference-mention/native.json")
    require(any(direction["verdict"]["verdict"] == "FAIL" for direction in dead["directions"]), "The dead-reference audit did not fail")
    records = list((out / "controls/commands").glob("*-statement-audit-dead-reference-mention/process.json"))
    require(len(records) == 1, "The dead-reference process record is absent")
    process = read_json(records[0])
    require(process["status"] == "success" and process["exit_code"] == 0, "The zero-exit failed-audit control differs")

    timeout = run("timeout", ["--case", "alpha-renaming"], False, timeout_ms=1)
    require(timeout["cases"][0]["statement_audit"] == "timeout", "The outer deadline did not stop Lean")
    traces = list((out / "timeout/commands").glob("*/lifecycle-trace.json"))
    require(len(traces) == 1, "The cancellation trace is absent")
    events = [event["event"] for event in read_json(traces[0])["events"]]
    require("termination_requested" in events and "cleanup_finished" in events, "The owned process cancellation lacks evidence")

    incompatible = run("lean-4.33", ["--fragment", "repair-corpus"], False)
    require(incompatible["cases"][0]["statement_audit"] == "unsupported", "The cross-version lane accepted an identity")
    proofs["fixture_blake3"] = "0" * 64
    stale = out / "stale-proofs.json"
    stale.write_text(json.dumps(proofs, ensure_ascii=False) + "\n")
    refused = run("stale", ["--case", source["id"], "--proofs", str(stale)], False)
    require(refused["statement_audit"] == "harness_error" and "Stale supplied proof identity" in refused["error"], "The stale proof input was not refused")

    environment = os.environ.copy()
    environment["SEMANTEQ_NO_PROOFAUDIT"] = "1"
    strict = run("fixed-profile", ["--case", "supplied-logical-rearrangement"], True, environment)
    require(strict["configuration"]["strict"] and strict["configuration"]["disabled_audits"] == [], "An ambient ablation changed the profile")
    receipt = {"schema": 1, "kind": "real_statement_audit_pilot", "passed": True,
               "commands": commands, "results": {"positive": len(positive["cases"]),
               "controls": len(controls["cases"]), "external_proofs": 2,
               "timeout_and_cancellation": True, "cross_version": "unsupported"}}
    (out / "pilot.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print("Pilot receipt: " + str(out / "pilot.json"))


if __name__ == "__main__":
    main()

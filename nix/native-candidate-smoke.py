#!/usr/bin/env python3
"""Exercise retained external assembly through a real security boundary."""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess

def memory_bound_control(root, role, prototype, proofs_root, template, access_bytes=8,
                        access_address=12296):
    artifact = json.loads((root / "native-artifact.json").read_text())
    bundle = json.loads((prototype / "bundle.json").read_text())
    prototype_identity = json.loads((prototype / "proof-identity.json").read_text())["identity"]
    case = json.loads((root / "case.json").read_text())
    data = (root / "final.bin").read_bytes()
    if list(data) != artifact["bytes"] or case != bundle["case"]:
        raise RuntimeError("The memory control differs from its captured bytes or case")
    source = (prototype / "certificate.ml").read_text()
    prefix, separator, _ = source.partition("let lab_generic_theorem = prove(")
    if not separator:
        raise RuntimeError("The canonical proof prefix is absent")
    before, separator, definition = prefix.partition("let lab_mc =")
    if not separator:
        raise RuntimeError("The captured code definition is absent")
    _, separator, after = definition.partition(";;")
    if not separator:
        raise RuntimeError("The captured code definition is incomplete")
    words = ";".join(f"word {value}" for value in data)
    prefix = before + f"let lab_mc = new_definition `lab_mc:byte list = [{words}]`;;" + after
    prefix = prefix.replace(f"(word pc,{len(bundle['artifact']['bytes'])})",
                            f"(word pc,{len(data)})")
    prefix = prefix.replace(str(bundle["artifact"]["code_address"]), str(artifact["code_address"]))
    old_digest = hashlib.sha256(bytes(bundle["artifact"]["bytes"])).hexdigest()
    digest = hashlib.sha256(data).hexdigest()
    prefix = prefix.replace(old_digest, digest)
    suffix = template.read_text()
    for marker, value in {
        "@@ADDRESS@@": str(artifact["code_address"]), "@@SIZE@@": str(len(data)),
        "@@WRITE@@": str(role in ("write", "byte-write")).lower(), "@@ROLE@@": role,
        "@@ACCESS_BYTES@@": str(access_bytes), "@@ACCESS_ADDRESS@@": str(access_address),
    }.items():
        suffix = suffix.replace(marker, value)
    identity = hashlib.sha256((prefix + suffix).encode()).hexdigest()
    prefix = prefix.replace(prototype_identity, identity)
    destination = root / "memory-bound"
    destination.mkdir()
    certificate = destination / "certificate.ml"
    certificate.write_text(prefix + suffix)
    shutil.copyfile(prototype / "lab_eval.ml", destination / "lab_eval.ml")
    (destination / "artifact.bin").write_bytes(data)
    (destination / "case.json").write_text(json.dumps(case, indent=2) + "\n")
    setup = json.loads((proofs_root / "setup.json").read_text())
    checker = pathlib.Path(setup["checker"]).resolve()
    if checker != pathlib.Path(bundle["checker_identity"]["checker_root"]).resolve():
        raise RuntimeError("The memory control uses a different checker from its proof prefix")
    kernel = checker / "bin/kernel"
    command = [str(kernel), str(certificate.resolve())]
    with (destination / "kernel.stdout").open("wb") as stdout:
        with (destination / "kernel.stderr").open("wb") as stderr:
            process = subprocess.run(command, stdout=stdout, stderr=stderr, timeout=1800)
    output = (destination / "kernel.stdout").read_text()
    rejected = (process.returncode == 0
                and f"COMPILER_LAB_MEMORY_BOUND_REJECT:{role}" in output.splitlines())
    result = {
        "schema": 1, "kind": "kernel_memory_bound_counterexample",
        "outcome": "rejected" if rejected else "unverified", "rejected": rejected,
        "command": command, "exit_code": process.returncode, "role": role,
        "artifact_sha256": digest, "code_address": artifact["code_address"],
        "certificate_sha256": hashlib.sha256(certificate.read_bytes()).hexdigest(),
        "semantics_sha256": hashlib.sha256((destination / "lab_eval.ml").read_bytes()).hexdigest(),
        "prototype_identity": prototype_identity, "proof_identity": identity,
        "checker_identity": bundle["checker_identity"],
        "access_output_bytes": access_bytes,
        "execution_output_bytes": 16 if role in ("write", "byte-write") else 8,
        "scope": "All scalar arguments for the fixed buffer state and witness addresses",
        "claim": "The exact artifact returns correct values but violates the original access bound",
    }
    (destination / "report.json").write_text(json.dumps(result, indent=2) + "\n")
    if not rejected:
        raise RuntimeError(f"The pinned kernel did not prove the {role} access violation")
    return result



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=pathlib.Path, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--proofs-root", type=pathlib.Path)
    parser.add_argument("--isolation", choices=["darwin", "apple-container"], default="darwin")
    parser.add_argument("--assembler", default="clang")
    parser.add_argument("--image", default="probe:x")
    parser.add_argument("--memory-controls-only", action="store_true")
    parser.add_argument("--prototype", type=pathlib.Path)
    parser.add_argument("--memory-roles", default="read,write,byte-write")
    args = parser.parse_args()
    root = args.out.resolve()
    root.mkdir(parents=True, exist_ok=False)
    binary = str(args.binary.resolve())
    fixtures = pathlib.Path(__file__).resolve().parents[1] / "src/native_candidate/fixtures"
    results = []

    def invoke(name, expected, extra, timeout_ms=30000):
        command = [binary, "native-candidate", "--out", str(root / name),
                   "--isolation", args.isolation, "--assembler", args.assembler,
                   "--image", args.image, "--timeout-ms", str(timeout_ms),
                   "--min-free-mib", "0"] + extra
        completed = subprocess.run(command, check=False, text=True, capture_output=True)
        report_path = root / name / "report.json"
        if not report_path.is_file():
            raise RuntimeError(f"{name}: report absent: {completed.stdout} {completed.stderr}")
        report = json.loads(report_path.read_text())
        results.append({"name": name, "command": command, "exit_code": completed.returncode,
                        "outcome": report.get("outcome"), "expected": expected})
        if report.get("outcome") != expected:
            raise RuntimeError(f"{name}: expected {expected}, got {report.get('outcome')}: {report.get('detail')}")
        if (completed.returncode == 0) != (expected == "pass"):
            raise RuntimeError(f"{name}: exit code differs from its report")
        return report

    def candidate(case, assembly):
        return ["--case", str(fixtures / f"{case}.json"), "--assembly", str(fixtures / f"{assembly}.s")]

    proof_args = ["--proofs-root", str(args.proofs_root.resolve())] if args.proofs_root else []
    if args.memory_controls_only:
        proof_fixtures = pathlib.Path(__file__).resolve().parents[1] / "src/validation/assembly_proof"
        prototype = args.prototype.resolve()
        for role, assembly, access_bytes, access_address in [
            ("read", "read-outside-input", 8, 12296),
            ("write", "write-outside-output", 8, 12296),
            ("byte-write", "write-byte-outside-output", 8, 12289),
        ]:
            if role not in args.memory_roles.split(","):
                continue
            name = f"buffers-outside-{role}"
            invoke(name, "crash", ["--case", str(proof_fixtures / "buffers.json"),
                                  "--assembly", str(proof_fixtures / f"memory-controls/{assembly}.s")])
            control = memory_bound_control(root / name, role, prototype,
                                           args.proofs_root.resolve(),
                                           proof_fixtures / "memory-controls/counterexample.ml",
                                           access_bytes, access_address)
            results.append({"name": f"memory-bound-{role}", **control})
        (root / "smoke-results.json").write_text(
            json.dumps({"schema": 1, "results": results, "fresh_proof_exercised": True}, indent=2) + "\n")
        print(json.dumps([{"name": item["name"], "rejected": item.get("rejected", item.get("outcome"))}
                          for item in results]))
        return
    scalar = invoke("scalar", "pass", candidate("scalar", "scalar") + proof_args,
                    timeout_ms=1800000 if proof_args else 30000)
    if proof_args:
        proof = scalar["proof"]
        if proof.get("outcome") != "pass" or proof.get("kernel_runs", 0) < 2:
            raise RuntimeError("The scalar artifact lacks two fresh kernel runs")
        if not proof.get("controls") or not all(control.get("rejected") for control in proof["controls"]):
            raise RuntimeError("A scalar artifact proof control did not reject")
        proof_fixtures = fixtures.parents[1] / "validation/assembly_proof"
        output_read = invoke("buffers-output-read", "unproved", [
            "--case", str(proof_fixtures / "buffers.json"),
            "--assembly", str(proof_fixtures / "memory-controls/read-output.s"),
        ] + proof_args, timeout_ms=1800000)
        if output_read.get("agreement") is not True:
            raise RuntimeError("The output-buffer read did not preserve the selected values")
        read_proof = output_read.get("proof", {})
        if read_proof.get("outcome") != "unverified" or read_proof.get("kernel_runs", 0) < 1:
            raise RuntimeError("The output-buffer read lacks an evaluated non-proof result")
        prototype = root / "buffers-output-read/external-proof"
        for role, assembly, access_bytes, access_address in [
            ("read", "read-outside-input", 8, 12296),
            ("write", "write-outside-output", 8, 12296),
            ("byte-write", "write-byte-outside-output", 8, 12289),
        ]:
            if role not in args.memory_roles.split(","):
                continue
            name = f"buffers-outside-{role}"
            invoke(name, "crash", ["--case", str(proof_fixtures / "buffers.json"),
                                  "--assembly", str(proof_fixtures / f"memory-controls/{assembly}.s")])
            control = memory_bound_control(root / name, role, prototype,
                                           args.proofs_root.resolve(),
                                           proof_fixtures / "memory-controls/counterexample.ml",
                                           access_bytes, access_address)
            results.append({"name": f"memory-bound-{role}", **control})
    measured = {}
    for name in ("scalar", "loop"):
        report = invoke(
            f"benchmark-{name}", "pass",
            candidate(name, name) + ["--benchmark-warmups", "1", "--benchmark-samples", "3"])
        kernel = report.get("kernel_batch_cost", {})
        if kernel.get("samples") != 3 or kernel.get("warmup_batches") != 1:
            raise RuntimeError(f"{name}: the kernel-batch protocol differs from the request")
        samples = kernel.get("batch_elapsed_ns", [])
        if len(samples) != 3 or not all(elapsed > 0 for elapsed in samples):
            raise RuntimeError(f"{name}: the raw kernel-batch samples are absent")
        if kernel.get("batch_inputs") != len(report.get("observations", [])):
            raise RuntimeError(f"{name}: a batch differs from the declared inputs")
        if kernel.get("artifact_sha256") != report.get("bytes_sha256"):
            raise RuntimeError(f"{name}: the measurement names another artifact")
        if not kernel.get("case_sha256"):
            raise RuntimeError(f"{name}: the measurement names no case")
        if kernel.get("clock") != "CLOCK_MONOTONIC_RAW":
            raise RuntimeError(f"{name}: the clock source differs")
        if kernel.get("host_os") != report.get("host_os") or kernel.get("host_arch") != report.get("host_arch"):
            raise RuntimeError(f"{name}: the host identity differs inside one report")
        if not report.get("execution_cost", {}).get("wall_ms"):
            raise RuntimeError(f"{name}: the whole-process measurement is absent")
        measured[name] = kernel
    if (measured["scalar"]["host_os"], measured["scalar"]["host_arch"]) != (
            measured["loop"]["host_os"], measured["loop"]["host_arch"]):
        raise RuntimeError("The two kernels ran on different hosts")
    if measured["scalar"]["artifact_sha256"] == measured["loop"]["artifact_sha256"]:
        raise RuntimeError("The two kernels share one artifact digest")
    if measured["scalar"]["case_sha256"] == measured["loop"]["case_sha256"]:
        raise RuntimeError("The two kernels share one case digest")
    invoke("branch", "pass", candidate("branch", "branch"))
    invoke("loop", "pass", candidate("loop", "loop"))
    invoke("switch", "pass", candidate("switch", "switch"))
    invoke("switch-wrong-result", "mismatch", candidate("switch", "wrong-result"))
    buffered = invoke("buffers", "pass", candidate("buffers", "buffers"))
    if buffered.get("output_stride") != 4 or len(buffered.get("observations", [])) != 16:
        raise RuntimeError("The buffer run did not retain all flattened observations")
    invoke("buffers-other-values", "pass", candidate("buffers-other-values", "buffers"))
    buffer_wrong = invoke("buffers-wrong-output", "mismatch", candidate("buffers", "buffers-wrong-output"))
    differing = buffer_wrong.get("comparisons", [])[-1]
    if differing["expected"] != differing["actual"] or differing["expected_output"] == differing["actual_output"]:
        raise RuntimeError("The buffer control did not isolate an output-word mismatch")
    invoke("buffers-abi", "abi_failure", candidate("buffers", "buffers-abi"))
    invoke("buffers-input-write", "crash", candidate("buffers", "buffers-input-write"))
    invoke("buffers-output-oob", "crash", candidate("buffers", "buffers-output-oob"))
    invoke("buffers-replay", "pass", ["--replay", str(root / "buffers")])
    wrong = invoke("wrong-result", "mismatch", candidate("scalar", "wrong-result"))
    if not any(not item["equal"] for item in wrong.get("comparisons", [])):
        raise RuntimeError("The wrong-result report omitted the exact mismatch")
    invoke("malformed", "malformed_assembly", candidate("scalar", "malformed"))
    invoke("abi", "abi_failure", candidate("scalar", "abi"))
    invoke("relocation", "unsupported_relocation", candidate("scalar", "relocation"))
    timeout = invoke("timeout", "timeout", candidate("scalar", "timeout"), timeout_ms=5000)
    if timeout.get("execution", {}).get("status") != "timeout":
        raise RuntimeError("The timeout control did not reach native execution")
    unavailable = candidate("scalar", "scalar") + ["--isolation", "unavailable"]
    command = [binary, "native-candidate", "--out", str(root / "unavailable-isolation"),
               "--min-free-mib", "0"] + unavailable
    completed = subprocess.run(command, check=False, text=True, capture_output=True)
    unavailable_report = json.loads((root / "unavailable-isolation/report.json").read_text())
    if completed.returncode == 0 or unavailable_report["outcome"] != "isolation_unavailable":
        raise RuntimeError("Unavailable isolation did not fail")
    results.append({"name": "unavailable-isolation", "command": command,
                    "exit_code": completed.returncode, "outcome": unavailable_report["outcome"]})
    invoke("replay", "pass", ["--replay", str(root / "scalar")] + proof_args,
           timeout_ms=1800000 if proof_args else 30000)
    for mutation in ["bytes", "specification", "claim", "incomplete"]:
        stale = root / f"stale-{mutation}-input"
        stale.mkdir()
        for filename in ["candidate.s", "case.json", "retained.json", "final.bin"]:
            shutil.copyfile(root / "scalar" / filename, stale / filename)
        if mutation == "bytes":
            data = bytearray((stale / "final.bin").read_bytes())
            data[0] ^= 1
            (stale / "final.bin").write_bytes(data)
        elif mutation == "specification":
            case = json.loads((stale / "case.json").read_text())
            case["steps"][0]["immediate"] ^= 1
            (stale / "case.json").write_text(json.dumps(case))
        elif mutation == "claim":
            retained = json.loads((stale / "retained.json").read_text())
            retained["profile"] = "changed-claim"
            (stale / "retained.json").write_text(json.dumps(retained))
        else:
            (stale / "final.bin").unlink()
        invoke(f"stale-{mutation}", "replay_identity_mismatch", ["--replay", str(stale)] + proof_args)
    corpus_command = [binary, "dataset", "--out", str(root / "corpus"), "--min-free-mib", "0",
                      "--case", str(fixtures / "scalar.json"),
                      "--case", str(fixtures / "buffers.json"),
                      "--case", str(fixtures / "buffers-other-values.json")]
    corpus_process = subprocess.run(corpus_command, check=False, text=True, capture_output=True)
    corpus_report = json.loads((root / "corpus/report.json").read_text())
    if corpus_process.returncode != 0 or corpus_report.get("outcome") != "pass":
        raise RuntimeError("The real buffer teacher export did not pass")
    if len(corpus_report["records"]) != 2:
        raise RuntimeError("The corpus did not merge semantically equal buffer variants")
    for entry in corpus_report["records"]:
        record_path = root / "corpus" / entry["record"]
        record = json.loads(record_path.read_text())
        if "buffers" not in record["prompt"]["specification"]:
            continue
        checker = json.loads((record_path.parent / "checker.json").read_text())
        if len(checker) != 2 or any(item["expected"] != item["teacher_actual"] for item in checker):
            raise RuntimeError("The merged buffer variants lack independent checker agreement")
        if "input" in record["prompt"]["specification"]["buffers"]:
            raise RuntimeError("The compilation prompt contains buffer input values")
    results.append({"name": "buffer-corpus", "command": corpus_command,
                    "exit_code": corpus_process.returncode, "outcome": corpus_report["outcome"]})
    def export_comparison(name, attempts, calls):
        command = [binary, "dataset", "--out", str(root / name), "--min-free-mib", "0",
                   "--case", str(fixtures / "scalar.json"),
                   "--attempt-budget", str(attempts), "--feedback-budget", str(calls)]
        process = subprocess.run(command, check=False, text=True, capture_output=True)
        report = json.loads((root / name / "report.json").read_text())
        if process.returncode != 0 or report["outcome"] != "pass":
            raise RuntimeError(f"{name}: comparison export failed")
        record_path = root / name / report["records"][0]["record"]
        record = json.loads(record_path.read_text())
        directory = record_path.parent
        feedback = json.loads((directory / "feedback.json").read_text())
        scored = json.loads((directory / "evaluator/scored.json").read_text())
        public_pairs = {tuple(pair) for case in feedback for pair in case["inputs"]}
        if any(tuple(pair) in public_pairs for case in scored for pair in case["inputs"]):
            raise RuntimeError("The public and scored inputs overlap")
        visible = json.dumps({"prompt": record["prompt"], "feedback": feedback})
        for case in scored:
            for pair in case["inputs"]:
                if any(str(word) in visible for word in pair):
                    raise RuntimeError("The prompt or feedback discloses a scored input")
        results.append({"name": name, "command": command, "exit_code": process.returncode,
                        "outcome": report["outcome"]})
        return directory, feedback, scored

    overfit, feedback_cases, scored_cases = export_comparison("overfit-export", 1, 1)
    overfit_args = ["--comparison", str(overfit), "--assembly", str(fixtures / "feedback-only.s")]
    feedback_report = invoke("overfit-feedback", "pass", overfit_args + ["--feedback"])
    if feedback_report["scored_set"]["outcome"] != "not_scored" or feedback_report["feedback_calls"] != 1:
        raise RuntimeError("The feedback report contains a score or a false call count")
    snapshot = json.loads((root / "overfit-feedback/comparison-run.json").read_text())
    if snapshot["scored"] is not None:
        raise RuntimeError("The intermediate snapshot retains scored inputs")
    for path in (root / "overfit-feedback").rglob("*"):
        if path.is_file() and path.suffix in (".json", ".c", ".s", ".txt"):
            text = path.read_text()
            for case in scored_cases:
                for pair in case["inputs"]:
                    if any(str(word) in text for word in pair):
                        raise RuntimeError(f"Feedback evidence discloses a scored input: {path}")
    overfit_score = invoke("overfit-final", "failure", overfit_args)
    if overfit_score["feedback_set"]["agreement"] is not True or overfit_score["scored_set"]["agreement"] is not False:
        raise RuntimeError("The overfit control does not separate feedback and score agreement")
    invoke("overfit-intermediate-replay", "pass", ["--replay", str(root / "overfit-feedback")])
    invoke("overfit-final-replay", "failure", ["--replay", str(root / "overfit-final")])

    private_score, _, _ = export_comparison("private-score-export", 1, 1)
    private_args = ["--comparison", str(private_score), "--assembly", str(fixtures / "scored-only.s")]
    invoke("private-score-feedback", "failure", private_args + ["--feedback"])
    scored_only = invoke("private-score-final", "pass", private_args)
    if scored_only["feedback_set"]["agreement"] is not False or scored_only["scored_set"]["agreement"] is not True:
        raise RuntimeError("Public feedback changed the private-set score")
    invoke("private-score-final-replay", "pass", ["--replay", str(root / "private-score-final")])

    repair, _, _ = export_comparison("comparison-export", 2, 2)
    base = ["--comparison", str(repair)]
    first = invoke("comparison-first", "failure", base + [
        "--assembly", str(fixtures / "wrong-result.s"), "--feedback"])
    final_feedback = invoke("comparison-feedback", "pass", base + [
        "--assembly", str(fixtures / "scalar.s"), "--feedback"])
    final = invoke("comparison-final", "pass", base + ["--assembly", str(fixtures / "scalar.s")])
    if first["feedback_calls"] != 1 or final_feedback["feedback_calls"] != 2 or final["feedback_calls"] != 2:
        raise RuntimeError("The report does not retain actual feedback call counts")
    if final["attempts"] != 2 or final["first_attempt"]["agreement"] is not False or final["scored_set"]["agreement"] is not True:
        raise RuntimeError("The first and final outcomes are not separate")
    if not (root / "comparison-final/submission-1.s").is_file() or not (root / "comparison-final/submission-2.s").is_file():
        raise RuntimeError("An intermediate candidate is absent")
    invoke("comparison-first-replay", "failure", ["--replay", str(root / "comparison-first")])
    invoke("comparison-final-replay", "pass", ["--replay", str(root / "comparison-final")])
    repeat_command = [binary, "native-candidate", "--out", str(root / "repeated-score"),
                      "--comparison", str(repair), "--assembly", str(fixtures / "scalar.s"),
                      "--min-free-mib", "0"]
    repeated = subprocess.run(repeat_command, check=False, text=True, capture_output=True)
    if repeated.returncode == 0:
        raise RuntimeError("A repeated scored-set check did not reject")
    results.append({"name": "repeated-score", "command": repeat_command,
                    "exit_code": repeated.returncode, "outcome": "rejected"})
    (root / "smoke-results.json").write_text(json.dumps({"schema": 1, "results": results,
        "fresh_proof_exercised": bool(proof_args)}, indent=2) + "\n")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Build the sealed local board from retained identities.

The builder reads the frozen dataset, the retained model outputs, and the
local tools. It writes a lock, a seal, a receipt store, and a replay report.
The builder writes no model weight. It uses no network.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from baseline import assemble, source
from native import physical_host
from protocol import (PARTITION_FIELDS, Objects, compact, json_value, read, sha,
                      structural, selection, validate_lock)
from timing import validate_policy

CASE_LABEL = "947828354a30933cf0741316b55de357b05d6c6bb14817effc392f4a6d4afbb1"
EVAL_STRUCTURAL = "319f6397e8fc14d01d4de9496b017fac88efaee5a1b3446bc1a3355fa248cf34"
EVAL_TEACHER_BYTES = "b6e79cb725dffcdad22ded31114028a328c2020dc4ca069a94ed7b03af98c4ed"
FREEZE_SHA = "9db42ad12dd624a7958d36c27b25454f6f9fc24c1168fadc41d25984c9463f47"
CASE_FILE_SHA = "d2fa121df06547550e3fa542e48e2e8a89e08d565bb577069f31779d2eb5b06e"
MODEL = "Qwen/Qwen3.8-27B"
REVISION = "1d4bf0f2ff6012fd82039f2fa52739d0dd7c60c0"
DERIVATION_SEED = b"heldout-board-20261130-private-v1"
MIN_FREE_MIB = 1024
MAX_STORAGE_MIB = 2048
TIMEOUT_MS = 60000
WALL_SECONDS = 120
MAX_STEPS = 4096
PROMPT_SHA = "32266b4833f0fa657d5eadd2676e9c2038cfcd1f9b3aafe847ea03a19a6e7c6f"

SUCCESS = {
    "label": "qwen-q3-adapted-disabled",
    "run": "adapted-disabled-" + CASE_LABEL,
    "candidate_sha256": "a52db8571f6e523d64ff3cac5e40607455585b8f399df0990d51e69844807e88",
    "metadata_sha256": "c7e0f66f444697fa141bec5bce28f6b6aef1310521130dbf9217b9e4c16a15bf",
    "outcome": "pass",
}
FAILURE = {
    "label": "qwen-q3-adapted-enabled-xhigh",
    "run": "adapted-enabled_xhigh-" + CASE_LABEL,
    "candidate_sha256": "4f3c82b3ed3a95017a7738945b0b363993585230c08ef17bf10bc61b3cd90503",
    "metadata_sha256": "83b5a25dddea5253eb46ba300edf320477382d5a4a3dc0f37b78912e3633ffcc",
    "outcome": "malformed_assembly",
}
PASS_FILES = ("report.json", "retained.json", "case.json", "candidate.s", "final.bin", "candidate.o",
              "checker.json", "storage.json", "isolation-execution.json", "candidate-options.json",
              "acceptance-profile.json", "object-inspection.json", "native-artifact.json")
FAIL_FILES = ("report.json", "retained.json", "case.json", "candidate.s", "checker.json", "storage.json",
              "candidate-options.json", "acceptance-profile.json")


def fail(message):
    raise SystemExit("seal_bundle: " + message)


def disk_free():
    return shutil.disk_usage("/").free


def put(objects, data):
    digest = sha(data)
    path = objects / digest
    if path.is_file():
        if read(path, len(data) + 1) != data:
            fail("object collision at " + digest)
    else:
        path.write_bytes(data)
    return digest


def put_json(objects, value):
    return put(objects, compact(value))


def file_sha(path):
    return sha(path.resolve(strict=True).read_bytes())


def native_run(release, clang, objdump, out, case_path, assembly, budgets, metadata=None):
    argv = [str(release), "native-candidate", "--out", str(out), "--case", str(case_path),
            "--assembly", str(assembly), "--assembler", str(clang), "--objdump", str(objdump),
            "--isolation", "darwin", "--timeout-ms", str(budgets["timeout_ms"]),
            "--max-storage-mib", str(budgets["max_storage_mib"]),
            "--min-free-mib", str(budgets["min_free_mib"]),
            "--max-steps", str(budgets["max_steps"])]
    if metadata is not None:
        argv += ["--metadata", str(metadata)]
    try:
        proc = subprocess.run(argv, capture_output=True, text=True,
                              timeout=budgets["wall_seconds"] + 60)
    except (OSError, subprocess.SubprocessError) as error:
        fail("native command failed: " + str(error))
    report_path = Path(out) / "report.json"
    if not report_path.is_file():
        fail("native command wrote no report: " + proc.stderr.strip())
    return proc, json_value(report_path.read_bytes())


def receipt(objects, out, names):
    result = {}
    for name in names:
        path = Path(out) / name
        if not path.is_file():
            fail("receipt file is absent: " + name)
        result[name] = put(objects, path.read_bytes())
    return result


def replay_command(board, bundle, lock_sha, seal_sha, receipts_sha, out, release, clang, objdump):
    return [sys.executable, str(board / "run.py"), "replay",
            "--lock", str(bundle / "lock.json"), "--lock-sha256", lock_sha,
            "--seal", str(bundle / "seal.json"), "--seal-sha256", seal_sha,
            "--receipts", str(bundle / "receipts.json"), "--receipts-sha256", receipts_sha,
            "--objects", str(bundle / "objects"),
            "--compiler-lab", str(release), "--assembler", str(clang),
            "--objdump", str(objdump), "--clang", str(clang), "--out", str(out)]


def run_replay(board, argv):
    try:
        return subprocess.run(argv, cwd=board, capture_output=True, text=True, timeout=900)
    except (OSError, subprocess.SubprocessError) as error:
        fail("replay command failed: " + str(error))


def derive_inputs(case):
    public = {tuple(pair) for pair in case["inputs"]}
    values, counter = [], 0
    while len(values) < 128:
        material = DERIVATION_SEED + b":" + CASE_LABEL.encode() + b":" + str(counter).encode()
        word = sha(material)
        pair = [int(word[0:16], 16), int(word[16:32], 16)]
        if tuple(pair) not in public and pair not in values:
            values.append(pair)
        counter += 1
    return case["inputs"], values, counter


def teacher_config(record):
    teacher = record["teacher"]
    return {key: teacher[key] for key in
            ("compiler", "compiler_lab_executable_sha256", "flags", "isa_flags", "optimization")}


def build(args):
    repo = Path(args.repo).resolve()
    board = repo / "validation/heldout_leaderboard"
    bundle = board / args.bundle
    research = Path(args.research).resolve()
    release = Path(args.compiler_lab).resolve()
    clang = Path(args.clang).resolve()
    objdump = Path(args.objdump).resolve()
    isolation = Path("/usr/bin/sandbox-exec")

    if bundle.exists():
        fail("the sealed directory exists. Move it before a new build.")
    for path in (release, clang, objdump, isolation, research / "prepared/freeze.json"):
        if not path.exists():
            fail("required path is absent: " + str(path))

    budgets = {"attempt_budget": 1, "feedback_budget": 0, "timeout_ms": TIMEOUT_MS,
               "wall_seconds": WALL_SECONDS, "max_storage_mib": MAX_STORAGE_MIB,
               "min_free_mib": MIN_FREE_MIB, "max_steps": MAX_STEPS}

    freeze_path = research / "prepared/freeze.json"
    freeze_bytes = freeze_path.read_bytes()
    freeze = json_value(freeze_bytes)
    if sha(freeze_bytes) != FREEZE_SHA:
        fail("the freeze digest differs")
    record_path = research / "dataset/eval" / CASE_LABEL / "record.json"
    record_bytes = record_path.read_bytes()
    record = json_value(record_bytes)
    rows = [row for row in freeze["records"] if row["semantic_identity"] == CASE_LABEL]
    if len(rows) != 1 or rows[0]["record_sha256"] != sha(record_bytes):
        fail("the eval record differs from the freeze")
    case_path = research / "cases/empty.json"
    case_bytes = case_path.read_bytes()
    case = json_value(case_bytes)
    if sha(case_bytes) != CASE_FILE_SHA:
        fail("the case file digest differs")
    if structural(case) != EVAL_STRUCTURAL:
        fail("the case structural identity differs")

    training, configs, config_seen = [], [], set()
    for row in freeze["records"]:
        path = research / "dataset" / row["split"] / row["semantic_identity"] / "record.json"
        data = path.read_bytes()
        if sha(data) != row["record_sha256"]:
            fail("a dataset record digest differs: " + row["semantic_identity"])
        item = json_value(data)
        config = teacher_config(item)
        marker = compact(config)
        if marker not in config_seen:
            config_seen.add(marker)
            configs.append(config)
        if row["split"] == "train":
            bytes_sha = item["teacher"].get("bytes_sha256")
            training.append({"semantic_sha256": row["semantic_identity"],
                             "structural_sha256": row["structural_identity"],
                             "bytes_sha256": bytes_sha})

    public_inputs, private_inputs, counter = derive_inputs(case)
    private_case = {**case, "inputs": private_inputs}
    if structural(private_case) != EVAL_STRUCTURAL:
        fail("the derived case structural identity differs")
    feedback = [case]
    private = [private_case]

    baseline_c = source(private_case)
    baseline_asm = assemble(baseline_c, clang, "aarch64-apple-darwin", [], WALL_SECONDS)
    if assemble(baseline_c, clang, "aarch64-apple-darwin", [], WALL_SECONDS) != baseline_asm:
        fail("the Clang baseline is not repeatable")

    bundle.mkdir()
    objects = bundle / "objects"
    objects.mkdir()

    policy = {"schema": 1, "semantic_identity": record["semantic_identity"],
              "feedback_identity": sha(compact(feedback)),
              "scored_identity": sha(compact(private)),
              "attempt_budget": budgets["attempt_budget"],
              "feedback_budget": budgets["feedback_budget"],
              "feedback_policy": "Retained primary inputs. No feedback call.",
              "selection": "First retained source. No replacement."}
    partition_id = sha(compact({key: policy[key] for key in PARTITION_FIELDS}))
    policy_pin = put_json(objects, policy)
    feedback_pin = put_json(objects, feedback)
    private_pin = put_json(objects, private)
    case_object_pin = put_json(objects, private_case)
    baseline_c_pin = put(objects, baseline_c)
    baseline_asm_pin = put(objects, baseline_asm)

    prompt_bytes = (research / "runs/qwen-mlx-q3-mnemonics64-20261101" / SUCCESS["run"] /
                    "prompt-messages.json").read_bytes()
    if sha(prompt_bytes) != PROMPT_SHA:
        fail("the prompt digest differs")
    prompt_pin = put(objects, prompt_bytes)

    entrants, sources = {}, {}
    for spec in (SUCCESS, FAILURE):
        run = research / "runs/qwen-mlx-q3-mnemonics64-20261101" / spec["run"]
        candidate_bytes = (run / "candidate.s").read_bytes()
        metadata_bytes = (run / "evaluation/generation-metadata.json").read_bytes()
        if sha(candidate_bytes) != spec["candidate_sha256"]:
            fail("a retained candidate digest differs: " + spec["label"])
        if sha(metadata_bytes) != spec["metadata_sha256"]:
            fail("a retained metadata digest differs: " + spec["label"])
        generation = json_value((run / "generation.json").read_bytes())
        entrants[spec["label"]] = {
            "model": MODEL, "revision": REVISION, "prompt_sha256": prompt_pin,
            "decoding": {"reasoning_mode": generation["reasoning_mode"],
                         "quantization": generation["quantization"]},
            "generation_limits": {"max_new_tokens": generation["max_new_tokens"],
                                  "max_time_seconds": generation["max_time_seconds"]},
            "seeds": [generation["seed"]]}
        sources[spec["label"]] = {"candidate": candidate_bytes, "metadata": metadata_bytes,
                                  "run": str(run.relative_to(research)),
                                  "outcome": spec["outcome"]}

    host = physical_host()
    host_lock = {"os": "macos", "arch": "aarch64", "target": "aarch64-apple-darwin",
                 "abi": "apple_aarch64", "isolation": "darwin", "cpu": host["cpu"],
                 "features": record["prompt"]["target_features"],
                 "physical_host_sha256": host["physical_host_sha256"]}
    tools = {"compiler_lab": file_sha(release), "assembler": file_sha(clang),
             "objdump": file_sha(objdump), "clang": file_sha(clang),
             "isolation": file_sha(isolation)}
    timing = None
    if args.timing_policy is not None:
        timing = json_value(Path(args.timing_policy).read_bytes())
        validate_policy(timing)
        if timing["host_sha256"] != host_lock["physical_host_sha256"]:
            fail("the timing policy host differs from the lock host")
        if timing["bootstrap_resamples"] > 10000:
            fail("the timing policy resample count exceeds the limit")
    lock = {"schema": 1, "kind": "heldout-leaderboard-lock",
            "split": {"rule": "Structural groups from the frozen dataset. The eval split stays out of training.",
                      "training": training, "teacher_configurations": [put_json(objects, c) for c in configs]},
            "groups": [{"case": CASE_LABEL, "partition": policy_pin, "feedback": feedback_pin,
                        "private": private_pin, "structural_sha256": EVAL_STRUCTURAL,
                        "teacher_bytes_sha256": EVAL_TEACHER_BYTES,
                        "baseline_c_sha256": baseline_c_pin,
                        "baseline_assembly_sha256": baseline_asm_pin}],
            "entrants": entrants, "host": host_lock, "tools": tools, "budgets": budgets,
            "baseline": {"name": "clang-O2", "flags": [], "wrapper_policy": "native-candidate-v1"},
            "proof": {"policy": "none", "checker_sha256": None, "controls": []},
            "timing": timing}
    lock_bytes = compact(lock)
    lock_sha = sha(lock_bytes)

    objects_view = Objects(objects)
    cases, overlap = validate_lock(lock, objects_view)
    if overlap != {"seen": 0, "unseen": 1, "unknown": 0}:
        fail("the byte overlap differs from the declared values")

    temp = Path(tempfile.mkdtemp(prefix="heldout-seal-"))
    try:
        case_file = temp / "case.json"
        case_file.write_bytes(compact(private_case))
        baseline_file = temp / "baseline.s"
        baseline_file.write_bytes(baseline_asm)
        proc, report = native_run(release, clang, objdump, temp / "baseline",
                                  case_file, baseline_file, budgets)
        if proc.returncode != 0 or report["outcome"] != "pass":
            fail("the baseline receipt does not pass: " + str(report.get("outcome")))
        baseline_receipt = put_json(objects, receipt(objects, temp / "baseline", PASS_FILES))

        ledgers, receipts, snapshots = {}, {}, {}
        for label, item in sources.items():
            assembly_file = temp / (label + ".s")
            assembly_file.write_bytes(item["candidate"])
            metadata_file = temp / (label + ".json")
            metadata_file.write_bytes(item["metadata"])
            proc, report = native_run(release, clang, objdump, temp / label,
                                      case_file, assembly_file, budgets, metadata_file)
            if report["outcome"] != item["outcome"]:
                fail("a retained receipt outcome differs: " + label)
            names = (PASS_FILES if item["outcome"] == "pass" else FAIL_FILES) + ("generation-metadata.json",)
            receipts[label] = put_json(objects, receipt(objects, temp / label, names))
            assembly_sha = sha(item["candidate"])
            metadata_sha = sha(item["metadata"])
            ledgers[label] = {CASE_LABEL: {
                "comparison_identity": partition_id,
                "submissions": [{"assembly_sha256": assembly_sha, "metadata_sha256": metadata_sha}],
                "feedback_calls": 0, "finalized": True}}
            snapshots[label] = {"schema": 1, "policy": policy, "feedback": feedback,
                                "scored": private, "feedback_only": False,
                                "ledger": {"comparison_identity": partition_id,
                                           "submissions": [{"assembly": list(item["candidate"]),
                                                            "assembly_sha256": assembly_sha,
                                                            "metadata": list(item["metadata"])}],
                                           "feedback_calls": 0, "finalized": True}}
    finally:
        shutil.rmtree(temp)

    seal = {"schema": 1, "kind": "heldout-leaderboard-seal", "lock_sha256": lock_sha,
            "ledgers": ledgers}
    seal_bytes = compact(seal)
    seal_sha = sha(seal_bytes)
    snapshot_pins = {label: put_json(objects, snap) for label, snap in snapshots.items()}
    index = {"schema": 1, "kind": "heldout-leaderboard-receipts", "lock_sha256": lock_sha,
             "seal_sha256": seal_sha, "baseline": {CASE_LABEL: [baseline_receipt]},
             "entrants": {label: {CASE_LABEL: {"comparison": snapshot_pins[label],
                                               "first": [receipts[label]], "final": [receipts[label]]}}
                          for label in receipts}}
    (bundle / "lock.json").write_bytes(lock_bytes)
    (bundle / "seal.json").write_bytes(seal_bytes)
    index_bytes = compact(index)
    (bundle / "receipts.json").write_bytes(index_bytes)
    receipts_sha = sha(index_bytes)
    selection(seal, lock, lock_sha, cases, objects_view)

    start_free = disk_free()
    report_path = bundle / "report.json"
    proc = run_replay(board, replay_command(board, bundle, lock_sha, seal_sha, receipts_sha,
                                            report_path, release, clang, objdump))
    if proc.returncode != 0:
        fail("the replay command failed: " + proc.stderr.strip())
    report = json_value(report_path.read_bytes())
    report_sha = sha(report_path.read_bytes())
    if report["size_ranks"]["first"] == [] or report["size_ranks"]["final"] == []:
        fail("the positive replay has no size rank")
    if report["timing_ranks"] != {"first": [], "final": []}:
        fail("the positive replay has a time rank without a supervisor")
    if report["entrants"][FAILURE["label"]]["final"]["passes"] != 0:
        fail("the failed entrant has a pass")
    if report["entrants"][FAILURE["label"]]["final"]["rows"][0]["outcome"] != FAILURE["outcome"]:
        fail("the failed entrant outcome differs")

    controls = bundle / "controls"
    controls.mkdir()
    wrong_out = controls / "wrong-digest-report.json"
    wrong = run_replay(board, replay_command(board, bundle, "0" * 64, seal_sha, receipts_sha,
                                             wrong_out, release, clang, objdump))
    if wrong.returncode != 1:
        fail("a wrong lock digest does not exit 1")
    (controls / "wrong-digest.json").write_text(json.dumps({
        "schema": 1, "kind": "heldout-leaderboard-control",
        "action": "Supply a wrong lock digest.",
        "exit_code": wrong.returncode,
        "stderr": wrong.stderr.strip(),
        "report_written": wrong_out.exists()}, indent=2, sort_keys=True) + "\n")

    changed_assembly = sources[SUCCESS["label"]]["candidate"].replace(b"eor\tx0, x0, x6",
                                                                     b"add\tx0, x0, x6")
    if changed_assembly == sources[SUCCESS["label"]]["candidate"]:
        fail("the changed assembly control did not change the source")
    changed_pin = put(objects, changed_assembly)
    changed = json_value(compact(seal))
    changed["ledgers"][SUCCESS["label"]][CASE_LABEL]["submissions"][0]["assembly_sha256"] = changed_pin
    changed_seal_bytes = compact(changed)
    changed_seal_sha = sha(changed_seal_bytes)
    changed_index = json_value(index_bytes)
    changed_index["seal_sha256"] = changed_seal_sha
    changed_index_bytes = compact(changed_index)
    changed_index_sha = sha(changed_index_bytes)
    control_dir = controls / "changed-seal"
    control_dir.mkdir()
    (control_dir / "seal.json").write_bytes(changed_seal_bytes)
    (control_dir / "receipts.json").write_bytes(changed_index_bytes)
    changed_out = controls / "changed-seal-report.json"
    changed_proc = run_replay(board, [
        sys.executable, str(board / "run.py"), "replay",
        "--lock", str(bundle / "lock.json"), "--lock-sha256", lock_sha,
        "--seal", str(control_dir / "seal.json"), "--seal-sha256", changed_seal_sha,
        "--receipts", str(control_dir / "receipts.json"), "--receipts-sha256", changed_index_sha,
        "--objects", str(objects),
        "--compiler-lab", str(release), "--assembler", str(clang),
        "--objdump", str(objdump), "--clang", str(clang), "--out", str(changed_out)])
    if changed_proc.returncode != 0:
        fail("the changed seal replay failed: " + changed_proc.stderr.strip())
    changed_report = json_value(changed_out.read_bytes())
    if changed_report["size_ranks"] != {"first": [], "final": []}:
        fail("the changed seal replay keeps a size rank")
    if changed_report["entrants"][SUCCESS["label"]]["final"]["passes"] != 0:
        fail("the changed seal replay keeps a pass")
    (controls / "changed-seal.json").write_text(json.dumps({
        "schema": 1, "kind": "heldout-leaderboard-control",
        "action": "Replace the sealed source digest and keep the comparison snapshot.",
        "mutation": "candidate.s eor changed to add",
        "changed_assembly_sha256": changed_pin,
        "seal_sha256": changed_seal_sha, "receipts_sha256": changed_index_sha,
        "report_sha256": sha(changed_out.read_bytes()),
        "passing_entrant_passes": 0,
        "size_ranks": changed_report["size_ranks"]}, indent=2, sort_keys=True) + "\n")

    (bundle / "evaluator-digests.json").write_text(json.dumps({
        "schema": 1, "kind": "heldout-leaderboard-local-digests",
        "lock_sha256": lock_sha, "seal_sha256": seal_sha, "receipts_sha256": receipts_sha,
        "custody": "Local evaluator build record. This file is not an independent owner attestation."},
        indent=2, sort_keys=True) + "\n")

    manifest = {
        "schema": 1, "kind": "heldout-leaderboard-sealed-bundle",
        "code_head": subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"],
                                             text=True).strip(),
        "source": {"freeze_sha256": FREEZE_SHA, "eval_record_sha256": sha(record_bytes),
                   "eval_record_path": str(record_path.relative_to(research)),
                   "case_file_sha256": CASE_FILE_SHA, "case_file_path": "cases/empty.json",
                   "corpus_lock_sha256": sha((research / "corpus.lock.json").read_bytes()),
                   "training_rows": len(training), "teacher_configurations": len(configs),
                   "prompt_sha256": prompt_pin},
        "partition": {"kind": "evaluator-derived score partition",
                      "derivation": "sha256(seed ':' case ':' counter) gives two u64 words. Skip public and repeated pairs.",
                      "seed": DERIVATION_SEED.decode(), "counter_final": counter,
                      "public_inputs": len(public_inputs), "scored_inputs": len(private_inputs),
                      "feedback_sha256": policy["feedback_identity"],
                      "scored_sha256": policy["scored_identity"],
                      "feedback_object": feedback_pin, "scored_object": private_pin,
                      "case_object": case_object_pin},
        "entrants": {label: {"run": item["run"],
                             "candidate_sha256": sha(item["candidate"]),
                             "metadata_sha256": sha(item["metadata"]),
                             "outcome": item["outcome"]}
                     for label, item in sources.items()},
        "host": host_lock, "tools": tools, "budgets": budgets,
        "baseline": {"name": "clang-O2", "flags": [],
                     "c_sha256": baseline_c_pin, "assembly_sha256": baseline_asm_pin},
        "replay": {"command": " ".join(replay_command(board, bundle, lock_sha, seal_sha, receipts_sha,
                                                      report_path, release, clang, objdump)),
                   "exit_code": proc.returncode, "report_sha256": report_sha,
                   "byte_overlap": report["byte_overlap"],
                   "size_ranks": report["size_ranks"],
                   "timing_ranks": report["timing_ranks"],
                   "entrants": {label: {"first_passes": report["entrants"][label]["first"]["passes"],
                                        "final_passes": report["entrants"][label]["final"]["passes"],
                                        "scheduled": report["entrants"][label]["final"]["scheduled"],
                                        "outcomes": [row["outcome"] for row
                                                     in report["entrants"][label]["final"]["rows"]]}
                                for label in report["entrants"]}},
        "controls": {"wrong_digest": str((controls / "wrong-digest.json").relative_to(bundle)),
                     "changed_seal": str((controls / "changed-seal.json").relative_to(bundle)),
                     "changed_seal_report": str(changed_out.relative_to(bundle))},
        "timing": {"status": "unavailable",
                   "missing_input": "An independent supervisor receipt with kind heldout-leaderboard-owner-timing. The file must carry the qualified supervisor SHA-256 and paired samples for the locked schedule. The operator must supply its owner digest outside the bundle. No such file exists on this host.",
                   "time_rank_claimed": False},
        "limits": ["The score partition is evaluator-derived. It is not the retained dataset partition.",
                   "The digests in evaluator-digests.json come from this local build. They are not an independent owner attestation.",
                   "The board runs on the local host only. No cross-host claim applies."],
        "disk_free_bytes": {"start": start_free, "end": disk_free()},
    }
    (bundle / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    print(json.dumps({"lock_sha256": lock_sha, "seal_sha256": seal_sha,
                      "receipts_sha256": receipts_sha, "report_sha256": report_sha,
                      "size_ranks": report["size_ranks"]}, indent=2))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", default="sealed")
    parser.add_argument("--timing-policy", type=Path)
    parser.add_argument("--repo", default=str(Path(__file__).resolve().parents[2]))
    parser.add_argument("--research",
                        default=str(Path(__file__).resolve().parents[2].parent /
                                    "learned-compiler-research"))
    parser.add_argument("--compiler-lab",
                        default=str(Path(__file__).resolve().parents[2] / "target/release/compiler-lab"))
    parser.add_argument("--clang",
                        default="/nix/store/2yfrcmkvspsrjhj283gdawqp37aghxva-clang-wrapper-21.1.8/bin/clang")
    parser.add_argument("--objdump",
                        default="/nix/store/3kng3lq3x887gb3f3ml6c95yqndp1igh-llvm-21.1.8/bin/llvm-objdump")
    build(parser.parse_args(argv))
    return 0


if __name__ == "__main__":
    sys.exit(main())

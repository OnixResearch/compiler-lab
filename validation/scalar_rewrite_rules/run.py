#!/usr/bin/env python3
"""Check a Lean proof for the frozen final-word scalar rule.

Run only source that you trust to execute on the host. This gate does not sandbox Lean.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import zipfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TOOLCHAIN = "leanprover/lean4:v4.33.1"
LEAN_REV = "819816b2e0a3bf405af45ae5c7af2491d8f5bee6"
EXPORT_REV = "15f6055e299ad5b89345e533cc2192f4cc00f659"
TOOLS = {
    "lean": LEAN_REV,
    "exporter": EXPORT_REV,
    "official_export": LEAN_REV,
    "nanoda": "8de7e0c4ed3052745a7f8725164efd9e76d84c56",
}
ROOT_DECL = "ScalarRewriteRules.xorCancel64"
DIRECT_IMPORT = "Init.Data.BitVec.Lemmas"
AXIOMS = ["Classical.choice", "Quot.sound", "propext"]
FORMAT = "3.1.0"
FINAL_WORD = "final-word"
CHECKSUM = "step-checksum"
EXIT = {"accepted": 0, "rejected": 1, "absent": 2, "error": 3}


class GateResult(Exception):
    def __init__(self, status, reason):
        self.status = status
        self.reason = reason


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def artifact(path):
    return {"path": str(path), "sha256": digest(path)}


def verify(record):
    path = Path(record["path"])
    if not path.is_file():
        raise GateResult("absent", f"Missing required file: {path}")
    if digest(path) != record["sha256"]:
        raise GateResult("error", f"File identity differs: {path}")
    return path


def authenticate_profile(path, receipt):
    if not path.is_file():
        raise GateResult("absent", f"Missing checker profile: {path}")
    contents = path.read_bytes()
    receipt["checker_profile"] = {
        "path": str(path), "sha256": hashlib.sha256(contents).hexdigest(),
    }
    manifest = json.loads(contents)
    if manifest["schema"] != 2:
        raise GateResult("error", "Unsupported checker profile schema")
    profile = manifest["profiles"].get(TOOLCHAIN)
    if profile is None:
        raise GateResult("absent", f"Missing pinned checker profile: {TOOLCHAIN}")
    if (profile["format"], profile["replay_toolchain"], profile["official_exporter_revision"]) != (
        FORMAT, TOOLCHAIN, EXPORT_REV
    ):
        raise GateResult("error", "Checker profile does not match the frozen pins")
    identities = receipt["checkers"] = {}
    for role, revision in TOOLS.items():
        record = profile.get(role)
        if record is None:
            raise GateResult("absent", f"Missing mandatory checker: {role}")
        if record["source_revision"] != revision:
            raise GateResult("error", f"Wrong source revision for {role}")
        identities[role] = record
        binary = verify(record)
        if not os.access(binary, os.X_OK):
            raise GateResult("absent", f"Checker is not executable: {role}")
    runtime = receipt["lean_runtime"] = profile["producer_runtime"]
    if not runtime or runtime != profile["replay_runtime"]:
        raise GateResult("error", "The profile must use the same pinned producer and replay runtime")
    for record in runtime:
        verify(record)
    return profile, {role: Path(item["path"]) for role, item in identities.items()}


def read_audit(output):
    value = json.loads(output)
    if not isinstance(value, dict):
        raise GateResult("error", "Invalid audit output")
    return value


def verify_imports(archive_path, distribution, sysroot, modules):
    releases = json.loads((ROOT / "src/validation/lean_recheck/releases.json").read_bytes())
    pinned = releases.get(archive_path.name)
    if pinned is None or pinned != distribution:
        raise GateResult("error", "Unsupported release archive or profile distribution")
    verify({"path": str(archive_path), "sha256": pinned["sha256"]})
    if DIRECT_IMPORT not in modules or not all(re.fullmatch(r"Init(?:\.[a-zA-Z0-9_]+)*", m) for m in modules):
        raise GateResult("error", "Unexpected module in the frozen import closure")
    imported = {}
    with zipfile.ZipFile(archive_path) as archive:
        names = set(archive.namelist())
        for module in sorted(set(modules)):
            base = "lib/lean/" + module.replace(".", "/")
            for suffix in (".olean", ".olean.server", ".olean.private", ".ir", ".ir.sig"):
                relative = base + suffix
                member = f"{archive_path.stem}/{relative}"
                install = sysroot / relative
                if suffix != ".olean" and member not in names and not install.exists():
                    continue
                with archive.open(member) as stream:
                    expected = hashlib.file_digest(stream, "sha256").hexdigest()
                verify({"path": str(install), "sha256": expected})
                imported[relative] = expected
    return imported


def check(args, receipt):
    if args.observation != FINAL_WORD:
        raise GateResult("rejected", "observation-mismatch")

    work = args.out
    source = work / "Candidate.lean"
    source.write_bytes(args.candidate.read_bytes())
    audit = work / "Audit.lean"
    audit.write_bytes((HERE / "Audit.lean").read_bytes())
    receipt["candidate"] = artifact(source)
    receipt["frozen_audit"] = artifact(audit)

    profile, tools = authenticate_profile(args.profiles, receipt)
    sysroot = tools["lean"].parent.parent
    parser_lib = tools["official_export"].parents[1] / "lib/lean"
    parser_module = parser_lib / "Export/Parse.olean"
    if not parser_module.is_file():
        raise GateResult("absent", f"Missing official export parser: {parser_module}")
    receipt["export_parser"] = artifact(parser_module)

    env = {"PATH": os.defpath, "LEAN_SYSROOT": str(sysroot), "LEAN_ABORT_ON_PANIC": "1"}
    stages = receipt["stages"]

    def run(stage, command, *, extra=None, stdout_name=None):
        spec = stages[stage] = {"argv": [str(arg) for arg in command]}
        stdout = work / (stdout_name or f"{stage}.stdout")
        stderr = work / f"{stage}.stderr"
        try:
            with stdout.open("wb") as out, stderr.open("wb") as err:
                proc = subprocess.run(spec["argv"], cwd=work, env={**env, **(extra or {})},
                                      stdin=subprocess.DEVNULL, stdout=out, stderr=err, timeout=300)
            spec["exit"] = proc.returncode
        except (FileNotFoundError, PermissionError) as error:
            raise GateResult("absent", f"Cannot execute {stage}: {error}") from error
        except subprocess.TimeoutExpired as error:
            raise GateResult("error", f"Timed out: {stage}") from error
        finally:
            spec.update(stdout=artifact(stdout), stderr=artifact(stderr))
        return proc.returncode, stdout, stderr

    def audit_stage(stage):
        code, _, _ = run(f"audit-{stage}", [tools["lean"], "Audit.lean"],
                         extra={"LEAN_PATH": str(parser_lib), "SCALAR_RULE_AUDIT": stage})
        if code:
            raise GateResult("error", f"Audit failed: {stage}")
        result = (work / "audit.json").rename(work / f"audit-{stage}.json")
        stages[f"audit-{stage}"]["result"] = artifact(result)
        return read_audit(result.read_bytes())

    code, version, _ = run("lean-version", [tools["lean"], "--version"])
    if code or not re.search(rb"version 4\.33\.1, [^\n]*commit 819816b2e0a3", version.read_bytes()):
        raise GateResult("error", "Lean version does not match the frozen pin")

    header = receipt["header_audit"] = audit_stage("header")
    if header["imports_match"] is not True:
        raise GateResult("rejected", "import-mismatch")
    receipt["distribution"] = {**profile["replay_distribution"], "path": str(args.archive)}
    receipt["import_artifacts"] = verify_imports(
        args.archive, profile["replay_distribution"], sysroot, header["closure"]
    )

    code, lean_stdout, lean_stderr = run("lean", [tools["lean"], "-o", "Candidate.olean", "Candidate.lean"])
    if code:
        raise GateResult("error", "Lean did not produce a checked declaration")
    receipt["module"] = artifact(work / "Candidate.olean")
    code, export, _ = run("exporter", [tools["exporter"], "Candidate", "--", ROOT_DECL],
                          extra={"LEAN_PATH": str(work)}, stdout_name="proof.ndjson")
    if code:
        raise GateResult("error", "Lean exporter failed")
    receipt["export"] = artifact(export)
    with export.open("rb") as stream:
        if json.loads(stream.readline())["meta"]["format"]["version"] != FORMAT:
            raise GateResult("error", "Wrong export format")

    closure = receipt["export_audit"] = audit_stage("export")
    if closure["exact_type"] is not True:
        raise GateResult("rejected", "theorem-type-mismatch")
    if set(closure["axioms"]) - set(AXIOMS):
        raise GateResult("rejected", "unapproved-axiom")
    if any(b"declaration uses 'sorry'" in p.read_bytes() for p in (lean_stdout, lean_stderr)):
        raise GateResult("rejected", "sorry-diagnostic")

    config = work / "nanoda.json"
    config.write_text(json.dumps({
        "export_file_path": str(export), "use_stdin": False, "num_threads": 1,
        "stack_size_bytes": 268435456, "permitted_axioms": AXIOMS,
        "unpermitted_axiom_hard_error": True, "unsafe_permit_all_axioms": False,
        "nat_extension": True, "string_extension": True, "print_success_message": True,
        "pp_to_stdout": True,
    }, sort_keys=True) + "\n")
    receipt["nanoda_config"] = artifact(config)

    for role, input_file, success in (
        ("official_export", export, rb"COMPILER_LAB_KERNEL_ACCEPTED: [1-9][0-9]* declarations"),
        ("nanoda", config, rb"Checked [1-9][0-9]* declarations with no errors"),
    ):
        verify(receipt["export"])
        verify(receipt["nanoda_config"])
        code, output, _ = run(role, [tools[role], input_file])
        stages[role]["accepted"] = code == 0 and any(
            re.fullmatch(success, line) is not None for line in output.read_bytes().splitlines()
        )
    if not all(stages[role]["accepted"] for role in ("official_export", "nanoda")):
        raise GateResult("error", "Mandatory replay did not confirm the proof")

    for record in [receipt[key] for key in ("candidate", "frozen_audit", "module", "export",
                                           "nanoda_config", "export_parser", "checker_profile")]:
        verify(record)
    for record in [*receipt["checkers"].values(), *receipt["lean_runtime"]]:
        verify(record)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--out", type=Path, required=True, help="New evidence directory")
    parser.add_argument("--profiles", type=Path, default=ROOT / ".tools/lean-recheck/profiles.json")
    parser.add_argument("--archive", type=Path, required=True, help="Pinned Lean release ZIP")
    parser.add_argument("--observation", choices=(FINAL_WORD, CHECKSUM), default=FINAL_WORD)
    args = parser.parse_args(argv)
    args.out = args.out.resolve()
    args.profiles = args.profiles.resolve()
    args.archive = args.archive.resolve()
    try:
        args.out.mkdir(parents=True, exist_ok=False)
    except OSError as error:
        parser.exit(3, f"Cannot create fresh evidence directory: {error}\n")
    receipt = {
        "schema": 1, "kind": "source-scalar-rule-proof", "rule": "double-xor-cancel-u64",
        "declaration": ROOT_DECL, "word_model": "BitVec 64", "side_conditions": [],
        "statement": "∀ (x y : BitVec 64), (x ^^^ y) ^^^ y = x",
        "observation": FINAL_WORD, "requested_observation": args.observation,
        "toolchain": TOOLCHAIN, "allowed_axioms": AXIOMS, "stages": {},
    }
    try:
        check(args, receipt)
        status, reason = "accepted", "fresh-lean-export-and-independent-replay"
    except GateResult as result:
        status, reason = result.status, result.reason
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as error:
        status, reason = "error", str(error)
    receipt.update(status=status, accepted=(status == "accepted"), reason=reason)
    (args.out / "receipt.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
    print(f"{status}: {reason}")
    return EXIT[status]


if __name__ == "__main__":
    raise SystemExit(main())

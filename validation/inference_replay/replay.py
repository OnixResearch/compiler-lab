#!/usr/bin/env python3
"""Inventory and replay the two restricted Inference Lab native-candidate records.

Use an independently reviewed SHA-256 of the restricted manifest. The manifest
links selected rows in the pinned checkout to exact bundles and tool pins.
See the synthetic manifest in test_replay.py for the schema. The trust boundary
includes Git, this runner, the pinned tools, and an operator-controlled offline
host with stable inputs. The manifest does not supply commands or environment.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import signal
import stat
import subprocess
import sys


REVISION = "6f4e316d20893ac41eb1737e59d6f1359de9a418"
RECEIPT_SHA256 = "bcfe2cef456e5971ce73bd58200f249eb13dcd46601d25ca7b5d0a8b43849779"
CHECKOUT_FILES = ("acceptance.json", "corpus.lock.json", "identities.lock.json")
CASES = {"qwen": ("proof", "pass"), "diffusiongemma": ("assembly", "malformed_assembly")}
PROFILES = {"scalar-u64-aarch64-v1", "bounded-buffers-u64-aarch64-v1"}
COMMAND = "native-candidate-replay"
CLAIM = "universal-lab-eval-result-termination-abi-event-memory-v2"
NIX_STORE = Path("/nix/store")
NIXPKGS = "f205b5574fd0cb7da5b702a2da51507b7f4fdd1b"
PROOF_ARCHIVES = {
    "d30e8239887b2348a063f82232a864de1cc2df15.tar.gz":
        "58850438cf40b60662d78911b44e1ecf406c0e00efd71a713fbce9020531ffa4",
    "5e2c9de8192c93396847692f7626d8d8ecee958c.tar.gz":
        "8bc94f6221bca8027645fb3bfc5d9437151445f1af99bd7bc6f50ac6727d3625",
}
PROOF_SOURCE_DIRS = {
    "hol-light-d30e8239887b2348a063f82232a864de1cc2df15",
    "s2n-bignum-5e2c9de8192c93396847692f7626d8d8ecee958c",
}
TARGETS = {"darwin": "aarch64-apple-darwin", "linux": "aarch64-unknown-linux-gnu"}
LINUX_TOOLS = {
    "assembler": "/usr/bin/clang-19", "objdump": "/usr/bin/llvm-objdump-19",
    "bwrap": "/usr/bin/bwrap", "gcc": "/usr/bin/aarch64-linux-gnu-gcc",
    "linker": "/usr/bin/ld.lld-19", "loader": "/lib/ld-linux-aarch64.so.1",
}
EXPORT_FIELDS = {"receipt", "historical", "status", "fresh"}
OUTCOMES = {
    "pass", "malformed_assembly", "unsupported_artifact", "unsupported_relocation",
    "reference_failure", "abi_failure", "mismatch", "crash", "unproved",
    "toolchain_unavailable", "inspection_unavailable", "isolation_unavailable",
    "unavailable", "resource_stop", "timeout", "unverified", "replay_identity_mismatch",
    "invalid_telemetry",
}
UNAVAILABLE = {
    "toolchain_unavailable", "inspection_unavailable", "isolation_unavailable",
    "unavailable", "resource_stop", "timeout", "unverified",
}
MIB = 1024 * 1024
NIX_CACHE = re.compile(r"cache/nix/fetcher-cache-v[0-9]+\.sqlite")


class Invalid(ValueError):
    pass


def require(condition, subject):
    if not condition:
        raise Invalid(subject)


def keys(value, expected, subject):
    require(isinstance(value, dict) and value.keys() == set(expected.split()), subject)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def is_digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def json_value(data):
    def unique(pairs):
        result = dict(pairs)
        require(len(pairs) == len(result), "Duplicate JSON key")
        return result

    def invalid_constant(_):
        raise Invalid("Non-finite JSON number")

    return json.loads(data, object_pairs_hook=unique, parse_constant=invalid_constant)


def json_digest(value):
    return digest(json.dumps(value, sort_keys=True, separators=(",", ":"),
                             ensure_ascii=True, allow_nan=False).encode())


def checker_digest(checker):
    # The private PATH alias for nix has a different path on every run.
    return json_digest({key: value for key, value in checker.items() if key != "nix"})


def pointer(value, path):
    for token in path.split("/")[1:]:
        token = token.replace("~1", "/").replace("~0", "~")
        if isinstance(value, dict) and token in value:
            value = value[token]
        elif isinstance(value, list) and re.fullmatch(r"0|[1-9][0-9]{0,8}", token) and int(token) < len(value):
            value = value[int(token)]
        else:
            raise Invalid("Historical row is absent")
    return value


def relative(value):
    require(isinstance(value, str) and bool(value) and "\x00" not in value and
            all(part not in ("", ".", "..") for part in value.split("/")), "Invalid relative path")
    return Path(value)


def absolute(value):
    require(isinstance(value, str) and "\x00" not in value and Path(value).is_absolute(),
            "Invalid absolute path")
    return Path(value)


def pinned_files(files):
    require(isinstance(files, dict), "Expected file pins")
    for path, expected in files.items():
        relative(path)
        require(is_digest(expected), "Invalid file pin")


def file_at(root, name):
    """Reject links below the explicit root. The input area must remain stable."""
    path = root
    for part in relative(name).parts:
        path = path / part
        require(not path.is_symlink(), "Symbolic link below input root")
    return path


def read_file(path, limit):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as source:
        require(stat.S_ISREG(os.fstat(source.fileno()).st_mode), "Input is not a regular file")
        data = source.read(limit + 1)
        require(len(data) <= limit, "Input exceeds its size limit")
        return data


def inspect(issues, subject, operation):
    try:
        return operation()
    except FileNotFoundError:
        issues.append({"input": subject, "state": "missing"})
    except (Invalid, json.JSONDecodeError, UnicodeError, NotADirectoryError, RecursionError):
        issues.append({"input": subject, "state": "changed"})
    except OSError:
        issues.append({"input": subject, "state": "unavailable"})
    return None


def check_digest(path, expected, limit=128 * MIB):
    data = read_file(path, limit)
    require(digest(data) == expected, "File digest differs")
    return data


def required_bundle(name, isolation):
    files = {"candidate.s", "case.json", "retained.json"}
    if name == "qwen":
        files.add("final.bin")
        if isolation == "linux":
            files.add("candidate.o")
    return files


def validate_manifest(data):
    manifest = json_value(data)
    keys(manifest, "schema checkout cases export", "Manifest fields differ")
    require(type(manifest["schema"]) is int and manifest["schema"] == 1, "Manifest schema differs")
    checkout = manifest["checkout"]
    keys(checkout, "revision files", "Checkout fields differ")
    require(checkout["revision"] == REVISION, "Checkout revision pin differs")
    pinned_files(checkout["files"])
    require({relative(path).name for path in checkout["files"]} == set(CHECKOUT_FILES) and
            len(checkout["files"]) == len(CHECKOUT_FILES), "Checkout file set differs")
    receipt = next(path for path in checkout["files"] if relative(path).name == "acceptance.json")
    require(checkout["files"][receipt] == RECEIPT_SHA256, "Acceptance receipt pin differs")
    keys(manifest["cases"], "qwen diffusiongemma", "Historical pair differs")
    pointers, row_digests = set(), set()
    for name, case in manifest["cases"].items():
        keys(case, "row bundle identity command tools proof prerequisites", "Case fields differ")
        row = case["row"]
        keys(row, "pointer sha256 stage verdict", "Historical row fields differ")
        require((row["stage"], row["verdict"]) == CASES[name] and is_digest(row["sha256"]),
                "Historical predicate differs")
        require(isinstance(row["pointer"], str) and row["pointer"].startswith("/") and
                not re.search(r"~(?![01])", row["pointer"]), "Invalid historical row pointer")
        pointers.add(row["pointer"])
        row_digests.add(row["sha256"])
        identity = case["identity"]
        keys(identity, "profile assembly_sha256 case_sha256 semantic_identity artifact_sha256",
             "Candidate identity fields differ")
        require(identity["profile"] in PROFILES and all(is_digest(identity[key]) for key in
                ("assembly_sha256", "case_sha256", "semantic_identity")), "Invalid candidate identity")
        require(is_digest(identity["artifact_sha256"]) if name == "qwen" else
                identity["artifact_sha256"] is None, "Artifact predicate differs")
        command = case["command"]
        keys(command, "selection isolation target timeout_ms wall_seconds max_storage_mib min_free_mib",
             "Command fields differ")
        isolation = command["isolation"]
        require(command["selection"] == COMMAND and isolation in TARGETS and
                command["target"] == TARGETS[isolation], "Replay command or target differs")
        for limit, minimum, maximum in [("timeout_ms", 1, 3600000), ("wall_seconds", 1, 86400),
                                        ("max_storage_mib", 1, 1048576), ("min_free_mib", 0, 1048576)]:
            require(type(command[limit]) is int and minimum <= command[limit] <= maximum, "Invalid limit")
        tools = case["tools"]
        names = ["compiler_lab", "assembler", "objdump"]
        names += ["sandbox-exec"] if isolation == "darwin" else list(LINUX_TOOLS.keys() - {"assembler", "objdump"})
        if name == "qwen":
            names.append("nix")
        keys(tools, " ".join(names), "Tool set differs")
        for tool, pin in tools.items():
            keys(pin, "path sha256", "Tool pin fields differ")
            path = absolute(pin["path"])
            require(is_digest(pin["sha256"]) and (isolation != "linux" or tool not in LINUX_TOOLS or
                    path == Path(LINUX_TOOLS[tool])), "Tool pin differs")
        bundle = case["bundle"]
        keys(bundle, "root files", "Bundle fields differ")
        relative(bundle["root"])
        pinned_files(bundle["files"])
        require(bundle["files"].keys() == required_bundle(name, isolation) and
                bundle["files"]["candidate.s"] == identity["assembly_sha256"] and
                (name != "qwen" or bundle["files"]["final.bin"] == identity["artifact_sha256"]),
                "Bundle pins differ")
        pinned_files(case["prerequisites"])
        proof = case["proof"]
        if name != "qwen":
            require(proof is None, "Assembly rejection does not request proof")
            continue
        keys(proof, "claim machine_proof max_steps root files source_dirs checker_identity_sha256 controls supplement",
             "Proof profile fields differ")
        require(proof["claim"] == CLAIM and proof["machine_proof"] in
                ("aarch64-symbolic-execution", "aarch64-loop-invariant") and
                type(proof["max_steps"]) is int and 1 <= proof["max_steps"] <= 1000000 and
                is_digest(proof["checker_identity_sha256"]), "Invalid proof profile")
        relative(proof["root"])
        pinned_files(proof["files"])
        require("setup.json" in proof["files"] and all(proof["files"].get(path) == checksum
                for path, checksum in PROOF_ARCHIVES.items()), "Proof setup or archive pins differ")
        require(sum(bool(NIX_CACHE.fullmatch(path)) for path in proof["files"]) == 1,
                "A single offline Nix fetcher cache pin is required")
        dirs = proof["source_dirs"]
        require(isinstance(dirs, list) and len(dirs) == len(PROOF_SOURCE_DIRS) and
                all(isinstance(path, str) for path in dirs) and set(dirs) == PROOF_SOURCE_DIRS,
                "Proof source roots differ")
        controls = proof["controls"]
        require(isinstance(controls, list) and all(isinstance(control, str) and control for control in controls) and
                len(controls) == len(set(controls)) and {"wrong-result", "unexpected-axiom"} <= set(controls),
                "Proof rejection control set differs")
        if proof["supplement"] is not None:
            keys(proof["supplement"], "path sha256", "Supplement pin fields differ")
            relative(proof["supplement"]["path"])
            require(is_digest(proof["supplement"]["sha256"]), "Supplement pin differs")
    require(len(pointers) == len(row_digests) == len(CASES), "Historical rows must be distinct")
    allowed = manifest["export"]
    require(isinstance(allowed, list) and all(isinstance(field, str) and field in EXPORT_FIELDS
            for field in allowed) and len(allowed) == len(set(allowed)), "Unapproved export field")
    return manifest, receipt


def local_git(checkout, *args):
    # Do not inherit credentials, alternate objects, replacement objects, or fetch configuration.
    env = {"PATH": os.defpath, "HOME": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_NO_LAZY_FETCH": "1", "GIT_TERMINAL_PROMPT": "0",
           "GIT_OPTIONAL_LOCKS": "0", "LC_ALL": "C"}
    return subprocess.run(["git", "--no-replace-objects", "-c", "protocol.allow=never",
                           "-C", str(checkout), *args], env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=15, check=False)


def checkout_inventory(checkout, pins, receipt, issues):
    if not checkout.is_dir() or not (checkout / ".git").exists():
        issues.append({"input": "checkout", "state": "missing"})
        return None
    try:
        head = local_git(checkout, "rev-parse", "--verify", "HEAD")
    except (OSError, subprocess.TimeoutExpired):
        issues.append({"input": "checkout_git", "state": "unavailable"})
        return None
    if head.returncode or head.stdout.strip() != REVISION.encode():
        issues.append({"input": "checkout_revision", "state": "changed"})
        return None
    documents = {}
    for name, expected in pins.items():
        try:
            blob = local_git(checkout, "cat-file", "blob", f"{REVISION}:{name}")
        except (OSError, subprocess.TimeoutExpired):
            issues.append({"input": name, "state": "unavailable"})
            continue
        if blob.returncode:
            issues.append({"input": name, "state": "missing"})
            continue
        if digest(blob.stdout) != expected:
            issues.append({"input": name, "state": "changed"})
            continue
        data = inspect(issues, name, lambda: check_digest(file_at(checkout, name), expected, 8 * MIB))
        if data is not None:
            documents[name] = inspect(issues, name, lambda: json_value(data))
    return documents.get(receipt)


def tool_path(pin):
    path = Path(pin["path"]).resolve(strict=True)
    check_digest(path, pin["sha256"])
    require(os.access(path, os.X_OK), "Tool is not executable")
    return path


def retained_matches(retained, identity):
    return (isinstance(retained, dict) and retained.get("schema") == 1 and
            all(retained.get(key) == identity[key] for key in
                ("profile", "case_sha256", "assembly_sha256", "semantic_identity")) and
            retained.get("bytes_sha256") == identity["artifact_sha256"])


def case_inventory(name, case, inputs, issues):
    bundle = case["bundle"]
    captured = {}
    for member, expected in bundle["files"].items():
        path = f"{bundle['root']}/{member}"
        data = inspect(issues, path, lambda: check_digest(file_at(inputs, path), expected,
                       4 * MIB if member == "candidate.o" else MIB))
        if data is not None:
            captured[member] = data
    if "retained.json" in captured:
        def check_retained():
            retained = json_value(captured["retained.json"])
            require(retained_matches(retained, case["identity"]), "Retained identity differs")
            if "candidate.o" in bundle["files"]:
                require(retained.get("object_sha256") == bundle["files"]["candidate.o"], "Object identity differs")
            elif name == "diffusiongemma":
                require("bytes_sha256" not in retained and "object_sha256" not in retained,
                        "Assembly rejection has a retained artifact")
        inspect(issues, "retained_identity", check_retained)
    tools = {tool: inspect(issues, f"tool:{tool}", lambda: tool_path(pin)) for tool, pin in case["tools"].items()}
    for path, expected in case["prerequisites"].items():
        inspect(issues, path, lambda: check_digest(file_at(inputs, path), expected))
    proof_root = None
    supplement = None
    nix_cache = None
    proof = case["proof"]
    setup_data = None
    if proof:
        for path, expected in proof["files"].items():
            member = f"{proof['root']}/{path}"
            data = inspect(issues, member, lambda: check_digest(file_at(inputs, member), expected,
                           MIB if path == "setup.json" else 128 * MIB))
            if path == "setup.json":
                setup_data = data
            if NIX_CACHE.fullmatch(path) and data is not None:
                nix_cache = (Path(path), data)
        for path in proof["source_dirs"]:
            member = f"{proof['root']}/{path}"
            def source_dir():
                require(stat.S_ISDIR(file_at(inputs, member).stat().st_mode), "Proof source is not a directory")
            inspect(issues, member, source_dir)
        def checker_root():
            root = file_at(inputs, proof["root"])
            setup = json_value(setup_data)
            require(isinstance(setup, dict) and setup.get("schema") == 2 and
                    setup.get("proof_accepted") is False and setup.get("nixpkgs") == NIXPKGS, "Proof setup differs")
            checker = absolute(setup.get("checker"))
            require(checker.parent == NIX_STORE and (root / "checker").resolve(strict=True) == checker,
                    "Checker closure path differs")
            for member in ("bin/kernel", "hol/ocaml-hol"):
                require(stat.S_ISREG((checker / member).stat().st_mode) and os.access(checker / member, os.X_OK),
                        "Checker closure executable differs")
            return root
        if setup_data is not None:
            proof_root = inspect(issues, "proof_checker_closure", checker_root)
        if proof["supplement"] is not None:
            path = proof["supplement"]["path"]
            supplement = inspect(issues, path, lambda: check_digest(file_at(inputs, path),
                                 proof["supplement"]["sha256"], MIB))
    return captured, tools, proof_root, supplement, nix_cache


def host_available(isolation):
    expected = "Darwin" if isolation == "darwin" else "Linux"
    return (platform.system() == expected and platform.machine() in ("arm64", "aarch64") and
            (isolation != "linux" or os.getuid() != 0))


def write_json(path, value):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(value, stream, indent=2, sort_keys=True, allow_nan=False)
        stream.write("\n")


def run_cli(case, workspace, captured, tools, proof_root, supplement, nix_cache):
    snapshot = workspace / "input"
    snapshot.mkdir(mode=0o700)
    for path, data in captured.items():
        (snapshot / path).write_bytes(data)
    out = workspace / "fresh"
    bin_dir = workspace / "bin"
    bin_dir.mkdir(mode=0o700)
    for tool in tools.keys() & {"sandbox-exec", "nix"}:
        (bin_dir / tool).symlink_to(tools[tool])
    home = workspace / "home"
    home.mkdir(mode=0o700)
    command = case["command"]
    isolation = command["isolation"]
    argv = [str(tools["compiler_lab"]), "native-candidate", "--replay", str(snapshot), "--out", str(out),
            "--isolation", isolation, "--assembler", case["tools"]["assembler"]["path"] if isolation == "linux"
            else str(tools["assembler"]), "--objdump", case["tools"]["objdump"]["path"] if isolation == "linux"
            else str(tools["objdump"]), "--timeout-ms", str(command["timeout_ms"]),
            "--max-storage-mib", str(command["max_storage_mib"]), "--min-free-mib", str(command["min_free_mib"])]
    if proof_root is not None:
        argv += ["--proofs-root", str(proof_root), "--max-steps", str(case["proof"]["max_steps"])]
    if supplement is not None:
        path = workspace / "supplement.json"
        path.write_bytes(supplement)
        argv += ["--supplement", str(path)]
    env = {"PATH": str(bin_dir), "HOME": str(home), "TMPDIR": str(home), "LANG": "C", "LC_ALL": "C",
           "NIX_CONFIG": "substituters =\nbuilders =\nconnect-timeout = 1\nflake-registry =\n"}
    if nix_cache is not None:
        relative_path, data = nix_cache
        cache_path = home / relative_path
        cache_path.parent.mkdir(parents=True)
        cache_path.write_bytes(data)
        env["XDG_CACHE_HOME"] = str(home / "cache")
    write_json(workspace / "invocation.json", {"argv": argv, "target": command["target"]})
    try:
        with (workspace / "stdout.log").open("xb") as stdout, (workspace / "stderr.log").open("xb") as stderr:
            with subprocess.Popen(argv, cwd=workspace, env=env, stdin=subprocess.DEVNULL, stdout=stdout,
                                  stderr=stderr, start_new_session=True) as child:
                try:
                    return child.wait(timeout=command["wall_seconds"]), out
                except (subprocess.TimeoutExpired, KeyboardInterrupt):
                    try:
                        os.killpg(child.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    raise
    except (OSError, subprocess.TimeoutExpired):
        return None, out


def output_json(out, name):
    value = json_value(read_file(file_at(out, name), 16 * MIB))
    require(isinstance(value, dict), "Fresh evidence is not an object")
    return value


def process(out, label):
    paths = list(file_at(out, "commands").glob(f"[0-9][0-9][0-9][0-9][0-9][0-9]-{label}"))
    require(len(paths) == 1, "Fresh process evidence is absent or ambiguous")
    return output_json(out, f"commands/{paths[0].name}/process.json")


def success(value):
    return isinstance(value, dict) and value.get("status") == "success" and value.get("exit_code") == 0


def assembly_rejection(case, out, report):
    stage = process(out, "assembly")
    # A sandbox, loader, or signal failure is not an assembler diagnostic.
    source = out / "candidate.s" if case["command"]["isolation"] == "darwin" else Path("/work/candidate.s")
    diagnostic = rf"^{re.escape(str(source))}:[1-9][0-9]*(?::[1-9][0-9]*)?: (?:fatal )?error:"
    stderr = stage.get("stderr")
    require(stage.get("status") == "failure" and stage.get("exit_code") == 1 and
            isinstance(stderr, str) and re.search(diagnostic, stderr, re.MULTILINE) and
            "[compiler-lab: output limit reached]" not in stderr and
            report.get("agreement") is False and report.get("accepted_artifacts") == 0 and
            report.get("proof", {}).get("outcome") == "unproved" and "execution" not in report and
            not (out / "final.bin").exists(), "Fresh assembly rejection predicate differs")


def proof_acceptance(case, out, report):
    expected = case["proof"]
    artifact_sha = case["identity"]["artifact_sha256"]
    proof = report.get("proof", {})
    identity = proof.get("identity")
    require(report.get("agreement") is True and report.get("accepted_artifacts") == 1 and
            report.get("bytes_sha256") == artifact_sha and success(report.get("execution")) and
            proof.get("outcome") == "pass" and proof.get("machine_proof") == expected["machine_proof"] and
            proof.get("kernel_runs") == 2 and is_digest(identity) and
            proof.get("supplement_applied") is (expected["supplement"] is not None),
            "Fresh proof admission predicate differs")
    controls = proof.get("controls")
    require(isinstance(controls, list) and len(controls) == len(expected["controls"]) and
            all(isinstance(control, dict) and isinstance(control.get("name"), str) and
                control.get("rejected") is True for control in controls) and
            {control["name"] for control in controls} == set(expected["controls"]), "Fresh controls differ")
    check_digest(file_at(out, "external-proof/artifact.bin"), artifact_sha, MIB)
    evidence = output_json(out, "external-proof/proof-identity.json")
    checker = output_json(out, "checker-identity.json")
    require(evidence.get("schema") == 2 and evidence.get("claim") == expected["claim"] and
            evidence.get("max_steps") == expected["max_steps"] and evidence.get("identity") == identity and
            evidence.get("checker_identity") == checker and checker.get("nix") == str(out.parent / "bin/nix") and
            checker_digest(checker) == expected["checker_identity_sha256"] and
            evidence.get("case") == output_json(out, "case.json"), "Fresh proof profile or case differs")
    artifact = evidence.get("artifact", {})
    convention = "apple_aarch64" if case["command"]["isolation"] == "darwin" else "system_v"
    require(artifact.get("target") == case["command"]["target"] and artifact.get("call_convention") == convention and
            digest(bytes(artifact.get("bytes", []))) == artifact_sha, "Fresh proof artifact or ABI differs")
    for round_name in ("initial", "independent-recheck"):
        label = f"external-proof_{round_name}"
        log = read_file(file_at(out, f"external-proof/{round_name}/kernel.stdout"), 128 * MIB)
        require(success(process(out, label)) and f"COMPILER_LAB_KERNEL_ACCEPT:{identity}".encode() in log.splitlines(),
                "Fresh kernel acceptance evidence differs")
    return identity


def evaluate_fresh(name, case, out, returncode, snapshot):
    if returncode not in (0, 1):
        return "execution_unavailable", None
    fresh = None
    try:
        report = output_json(out, "report.json")
        outcome = report.get("outcome")
        require(report.get("schema") == 1 and report.get("kind") == "native_candidate" and
                report.get("replay") == str(snapshot) and report.get("generation_metadata_trusted") is False and
                report.get("passed") is (returncode == 0) and (outcome == "pass") == (returncode == 0),
                "Fresh report identity differs")
        fresh = {"stage": None, "verdict": outcome if outcome in OUTCOMES else "other"}
        if outcome in UNAVAILABLE:
            return "execution_unavailable", fresh
        if outcome == "replay_identity_mismatch":
            return "fresh_identity_mismatch", fresh
        identity = case["identity"]
        if not (report.get("profile") == identity["profile"] and report.get("reference") == "valid" and
                report.get("assembly_sha256") == identity["assembly_sha256"] and
                report.get("semantic_identity") == identity["semantic_identity"] and
                retained_matches(report.get("previous_identity"), identity)):
            return "fresh_identity_mismatch", fresh
        try:
            check_digest(file_at(out, "candidate.s"), identity["assembly_sha256"], MIB)
            check_digest(file_at(out, "case-original.json"), case["bundle"]["files"]["case.json"], MIB)
            if outcome == "pass" and name == "qwen":
                require(report.get("bytes_sha256") == identity["artifact_sha256"], "Fresh artifact identity differs")
                check_digest(file_at(out, "final.bin"), identity["artifact_sha256"], MIB)
        except Invalid:
            return "fresh_identity_mismatch", fresh
        if outcome != CASES[name][1]:
            fresh["stage"] = {"unsupported_artifact": "artifact_admission",
                              "unsupported_relocation": "artifact_admission", "unproved": "proof",
                              "abi_failure": "execution", "mismatch": "execution",
                              "crash": "execution", "pass": "execution"}.get(outcome)
            return "different_verdict", fresh
        tools = report.get("tools", {})
        require(success(process(out, "compiler-identity")) and
                tools.get("executable_sha256") == case["tools"]["assembler"]["sha256"] and
                tools.get("compiler_lab_executable_sha256") == case["tools"]["compiler_lab"]["sha256"],
                "Fresh assembly tool identity differs")
        if name == "qwen":
            require(success(process(out, "assembly")) and
                    tools.get("inspection", {}).get("sha256") == case["tools"]["objdump"]["sha256"],
                    "Fresh inspection tool identity differs")
            fresh["proof_identity"] = proof_acceptance(case, out, report)
        else:
            assembly_rejection(case, out, report)
        fresh["stage"] = CASES[name][0]
        return "reproduced", fresh
    except (OSError, ValueError, TypeError, AttributeError, RecursionError):
        return "evidence_mismatch", fresh


def export_view(record, allowed):
    # New object, fixed IDs and vocabularies. Do not copy any input text or reference.
    export = {"schema": 1, "cases": {name: {} for name in CASES}}
    if "receipt" in allowed and record["receipt_verified"]:
        export["receipt"] = {"revision": REVISION, "sha256": RECEIPT_SHA256}
    for name, result in record["cases"].items():
        item = export["cases"][name]
        if "historical" in allowed and result["historical"] is not None:
            stage, verdict = CASES[name]
            item["historical"] = {"stage": stage, "verdict": verdict}
        if "status" in allowed:
            item["status"] = result["status"]
        if "fresh" in allowed and result["status"] == "reproduced":
            fresh = result["fresh"]
            item["fresh"] = {"stage": fresh["stage"], "verdict": fresh["verdict"]}
    return export


def run(args):
    pin = args.manifest_sha256
    require(is_digest(pin), "Invalid reviewed manifest digest")
    manifest, receipt = validate_manifest(check_digest(args.manifest, pin, MIB))
    checkout, inputs = args.checkout.resolve(), args.inputs.resolve()
    out = args.out.parent.resolve(strict=True) / args.out.name
    require(out.name not in ("", ".", "..") and not out.is_relative_to(checkout) and not out.is_relative_to(inputs),
            "Output must be outside the checkout and input root")
    parent = out.parent.stat()
    require(parent.st_uid == os.getuid() and parent.st_mode & 0o022 == 0,
            "The output parent must be owner-controlled")
    out.mkdir(mode=0o700)
    shared = []
    receipt_document = checkout_inventory(checkout, manifest["checkout"]["files"], receipt, shared)
    record = {"schema": 1, "manifest_sha256": pin, "checkout": manifest["checkout"],
              "receipt_verified": receipt_document is not None, "checkout_issues": shared, "cases": {}}
    for name in CASES:
        case = manifest["cases"][name]
        workspace = out / name
        workspace.mkdir(mode=0o700)
        issues = []
        historical = None
        if receipt_document is not None:
            def historical_row():
                row = pointer(receipt_document, case["row"]["pointer"])
                require(isinstance(row, dict) and json_digest(row) == case["row"]["sha256"],
                        "Historical row digest differs")
                return {"stage": CASES[name][0], "verdict": CASES[name][1], "receipt_row": row}
            historical = inspect(issues, "historical_row", historical_row)
        inventory = case_inventory(name, case, inputs, issues)
        result = {"historical": historical, "binding": case, "input_issues": issues, "fresh": None}
        if shared or issues:
            result["status"] = "inputs_blocked"
        elif not args.execute:
            result["status"] = "ready"
        elif not host_available(case["command"]["isolation"]):
            issues.append({"input": "isolation_host", "state": "unavailable"})
            result["status"] = "inputs_blocked"
        else:
            returncode, fresh_out = run_cli(case, workspace, *inventory)
            result["status"], result["fresh"] = evaluate_fresh(name, case, fresh_out, returncode, workspace / "input")
            result["exit_code"] = returncode
        record["cases"][name] = result
        write_json(workspace / "record.json", result)
    write_json(out / "inventory.json", record)
    if args.local_export:
        write_json(out / "export.json", export_view(record, manifest["export"]))
    expected = "reproduced" if args.execute else "ready"
    return 0 if all(result["status"] == expected for result in record["cases"].values()) else 1


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkout", type=Path, required=True, help="Explicit read-only historical checkout")
    parser.add_argument("--inputs", type=Path, required=True, help="Restricted bundle and proof root")
    parser.add_argument("--manifest", type=Path, required=True, help="Reviewed restricted input manifest")
    parser.add_argument("--manifest-sha256", required=True, help="Independent pin for the reviewed manifest")
    parser.add_argument("--out", type=Path, required=True, help="New local directory with an existing private parent")
    parser.add_argument("--execute", action="store_true", help="Run the pinned CLI on an offline supported host")
    parser.add_argument("--offline-host", action="store_true", help="Confirm host egress is denied, including build services")
    parser.add_argument("--local-export", action="store_true", help="Write the allowlist projection locally. No transfer.")
    args = parser.parse_args(argv)
    if args.execute and not args.offline_host:
        parser.error("--execute requires --offline-host")
    previous_umask = os.umask(0o077)
    try:
        return run(args)
    except (OSError, ValueError, TypeError, RecursionError):
        print("Replay refused. Check the manifest pins and local output path.", file=sys.stderr)
        return 2
    finally:
        os.umask(previous_umask)


if __name__ == "__main__":
    sys.exit(main())

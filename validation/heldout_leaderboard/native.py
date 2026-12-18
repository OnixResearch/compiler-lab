"""Bounded native receipt verification and replay on the locked host."""
import os
from pathlib import Path
import platform
import re
import signal
import subprocess
import tempfile

from baseline import assemble, image, source
from protocol import MIB, compact, digest, identity, integer, json_value, read, require, sha

HOST_TOOLS = {"darwin": "/usr/bin/sandbox-exec", "linux": "/usr/bin/bwrap"}
INPUTS = {"candidate.s", "case.json", "retained.json", "candidate.o", "final.bin", "generation-metadata.json"}
FILES = INPUTS | {"report.json", "checker.json", "candidate-options.json", "acceptance-profile.json",
                  "isolation-execution.json", "storage.json", "object-inspection.json", "native-artifact.json",
                  "checker-identity.json", "external-proof/proof-identity.json", "external-proof/artifact.bin",
                  "external-proof/initial/kernel.stdout", "external-proof/independent-recheck/kernel.stdout"}
FAILURES = {"mismatch", "abi_failure", "malformed_assembly", "unsupported_artifact", "unsupported_relocation",
            "crash", "timeout", "unproved", "malformed_output", "resource_exhaustion"}


def physical_host():
    system = platform.system()
    if system == "Darwin":
        output = subprocess.check_output(["/usr/sbin/ioreg", "-rd1", "-c", "IOPlatformExpertDevice"], timeout=5)
        match = re.search(rb'"IOPlatformUUID"\s*=\s*"([0-9A-Fa-f-]+)"', output)
        require(match is not None, "Physical host identifier unavailable")
        machine_id = match[1].lower()
        cpu = subprocess.check_output(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"], timeout=5).decode().strip()
    else:
        require(system == "Linux", "Unsupported local operating system")
        machine_id = read(Path("/etc/machine-id").resolve(), 4096).strip()
        cpuinfo = read(Path("/proc/cpuinfo"), 2 * MIB).decode()
        cpu = next((line.split(":", 1)[1].strip() for line in cpuinfo.splitlines()
                    if line.startswith(("model name", "CPU part"))), "")
    require(bool(machine_id and cpu), "Local host or CPU identifier unavailable")
    return {"os": "macos" if system == "Darwin" else "linux",
            "arch": "aarch64" if platform.machine() in ("arm64", "aarch64") else platform.machine(),
            "cpu": cpu, "physical_host_sha256": sha(machine_id)}


def checked_baseline(lock, group, cases, objects, clang):
    c = objects.get(group["baseline_c_sha256"], MIB)
    require(all(source(case) == c for case in cases), "Baseline source differs from locked case semantics")
    asm = objects.get(group["baseline_assembly_sha256"], MIB)
    require(assemble(c, clang, lock["host"]["target"], lock["baseline"]["flags"],
                     lock["budgets"]["wall_seconds"]) == asm, "Clang -O2 output differs from lock")


def verify_proof(get, report, case, retained, lock):
    proof, policy = report["proof"], lock["proof"]
    if policy["policy"] == "none":
        require(proof.get("outcome") == "unproved" and report.get("accepted_artifacts") == 0,
                "Undeclared proof evidence")
        return None
    controls = proof["controls"]
    require(proof["outcome"] == "pass" and proof["kernel_runs"] == 2 and digest(proof["identity"]) and
            proof.get("supplement_applied") is False and report.get("accepted_artifacts") == 1 and
            len(controls) == len(policy["controls"]) and {row["name"] for row in controls} == set(policy["controls"]) and
            all(row["rejected"] is True for row in controls), "Incomplete exact artifact proof")
    checker = json_value(get("checker-identity.json"))
    proof_record = json_value(get("external-proof/proof-identity.json"))
    artifact = proof_record["artifact"]
    require(identity({k: v for k, v in checker.items() if k != "nix"}) == policy["checker_sha256"] and
            proof_record["checker_identity"] == checker and proof_record["identity"] == proof["identity"] and
            proof_record["schema"] == 2 and proof_record["case"] == case and
            proof_record["claim"] == "universal-lab-eval-result-termination-abi-event-memory-v2" and
            proof_record["max_steps"] == lock["budgets"]["max_steps"] and
            artifact["target"] == lock["host"]["target"] and artifact["call_convention"] == lock["host"]["abi"] and
            sha(bytes(artifact["bytes"])) == retained["bytes_sha256"] and
            sha(get("external-proof/artifact.bin")) == retained["bytes_sha256"], "Proof identity differs")
    for round_name in ("initial", "independent-recheck"):
        log = get(f"external-proof/{round_name}/kernel.stdout")
        require(f"COMPILER_LAB_KERNEL_ACCEPT:{proof['identity']}".encode() in log.splitlines(),
                "Missing kernel acceptance")
    # The proof identity includes the temporary assembly path. Each kernel checks its own identity.
    return policy["checker_sha256"]

def verify(get, lock, case, semantic, selected):
    """Derive the result and byte count from the retained or fresh evidence."""
    def data(name):
        return json_value(get(name))

    report, retained = data("report.json"), data("retained.json")
    profile = "bounded-buffers-u64-aarch64-v1" if case.get("buffers") is not None else "scalar-u64-aarch64-v1"
    source_sha = selected["assembly_sha256"]
    require(data("case.json") == case and sha(get("candidate.s")) == source_sha and retained["schema"] == 1 and
            retained["case_sha256"] == sha(compact(case)) and retained["assembly_sha256"] == source_sha and
            retained["semantic_identity"] == semantic and retained["profile"] == profile,
            "Native receipt source or case differs")
    if selected["metadata_sha256"] is not None:
        require(sha(get("generation-metadata.json")) == selected["metadata_sha256"], "Declared metadata differs")
    host, budget = lock["host"], lock["budgets"]
    require(report["schema"] == 1 and report["kind"] == "native_candidate" and report["reference"] == "valid" and
            report["profile"] == profile and report["semantic_identity"] == semantic and
            report["assembly_sha256"] == source_sha and report["generation_metadata_trusted"] is False and
            report["host_os"] == host["os"] and report["host_arch"] == host["arch"], "Native report identity differs")
    options, acceptance = data("candidate-options.json"), data("acceptance-profile.json")
    proof_required = lock["proof"]["policy"] != "none"
    require(options["isolation"] == host["isolation"] and options["max_steps"] == budget["max_steps"] and
            (options["proofs_root"] is not None) == proof_required and options["supplement"] is None and
            options["benchmark_samples"] == options["benchmark_warmups"] == 0 and
            all(options["common"][name] == budget[name] for name in ("timeout_ms", "max_storage_mib", "min_free_mib")) and
            acceptance["require_abi"] is True and acceptance["require_exact_outputs"] is True and
            acceptance["require_proof"] is proof_required and acceptance["security_boundary"] == host["isolation"] and
            acceptance["max_steps"] == budget["max_steps"] and data("storage.json")["error"] is None,
            "Native replay bounds or acceptance policy differs")
    tool = report["tools"]
    require(tool["executable_sha256"] == lock["tools"]["assembler"] and
            tool["compiler_lab_executable_sha256"] == lock["tools"]["compiler_lab"], "Native tool identity differs")
    verdict = report["outcome"]
    require((verdict == "pass" or verdict in FAILURES) and report["passed"] is (verdict == "pass"),
            "Native receipt unavailable or incomplete")
    if verdict != "pass":
        return {"outcome": verdict, "comparisons": report.get("comparisons", [])}
    execution = report["execution"]
    require(report["agreement"] is True and execution["status"] == "success" and
            type(execution["exit_code"]) is int and execution["exit_code"] == 0 and
            tool["inspection"]["sha256"] == lock["tools"]["objdump"], "Native pass evidence differs")
    isolation = data("isolation-execution.json")
    require(isolation["process_limits_are_not_isolation"] is True, "Native isolation evidence differs")
    if host["isolation"] == "darwin":
        require(isolation["boundary"] == "Darwin Seatbelt security policy" and isolation["network"] == "deny" and
                isolation["writes"] == "deny" and isolation["fork"] is False, "Darwin execution boundary differs")
    else:
        require(isolation["status"] == "verified" and isolation["cleanup"] == "verified_init_exit" and
                isolation["kind"] == "execute" and isolation["target"] == host["target"] and
                isolation["bubblewrap_sha256"] == lock["tools"]["isolation"] and
                isolation["identity"]["text_sha256"] == retained["bytes_sha256"], "Linux execution boundary differs")
        require(sha(get("candidate.o")) == retained["object_sha256"], "Retained native object differs")
    checker, buffers = data("checker.json"), case.get("buffers")
    stride = 1 if buffers is None else 1 + buffers["output_len"]
    expected, observations, comparisons = checker["expected"], report["observations"], report["comparisons"]
    require(checker["inputs"] == case["inputs"] and checker["buffers"] == buffers and
            report["output_stride"] == stride and len(expected) == stride * len(case["inputs"]) and
            all(integer(word, 0, 2**64 - 1) for word in expected) and
            compact(observations) == compact(expected) and len(comparisons) == len(case["inputs"]),
            "Incomplete private outputs")
    for i, (pair, comparison) in enumerate(zip(case["inputs"], comparisons)):
        wanted = expected[i * stride:(i + 1) * stride]
        exact = {"input": pair, "expected": wanted[0], "actual": wanted[0], "expected_output": wanted[1:],
                 "actual_output": wanted[1:], "abi_status": 0, "equal": True}
        require(identity(comparison) == identity(exact), "Private return, buffer, or ABI differs")
    projected = image(report, data("object-inspection.json"), data("native-artifact.json"), get("final.bin"),
                      target=host["target"], abi=host["abi"])
    require(projected["sha256"] == retained["bytes_sha256"], "Retained callable image differs")
    return {"outcome": "pass", "image": projected, "expected": expected,
            "proof": verify_proof(get, report, case, retained, lock)}


class Replay:
    def __init__(self, lock, objects, paths, proofs_root, root):
        self.lock, self.objects, self.root = lock, objects, root
        self.proofs_root = proofs_root
        actual = physical_host()
        require(all(lock["host"][key] == value for key, value in actual.items()), "Locked physical host differs")
        require((proofs_root is not None) == (lock["proof"]["policy"] != "none"), "Required proof closure unavailable")
        if proofs_root is not None:
            require(proofs_root.is_dir(), "Proof closure unavailable")
        self.tools = {role: Path(path).absolute() for role, path in paths.items()}
        self.tools["isolation"] = Path(HOST_TOOLS[lock["host"]["isolation"]])
        for role, path in self.tools.items():
            require(sha(read(path.resolve(strict=True), 256 * MIB)) == lock["tools"][role] and
                    os.access(path, os.X_OK), "Local tool digest differs")

    def check_baseline(self, group, cases):
        checked_baseline(self.lock, group, cases, self.objects, self.tools["clang"])

    def __call__(self, receipt, case, semantic, selected):
        files = self.objects.json(receipt)
        require(isinstance(files, dict) and files.keys() <= FILES, "Unknown native receipt files")
        captured = {name: self.objects.get(pin, MIB if name in INPUTS - {"candidate.o"} else 32 * MIB)
                    for name, pin in files.items()}
        require(("generation-metadata.json" in captured) == (selected["metadata_sha256"] is not None),
                "Declared source metadata differs")
        saved = verify(captured.__getitem__, self.lock, case, semantic, selected)
        if saved["outcome"] == "pass":
            require("candidate.o" in captured, "Retained object absent")
        with tempfile.TemporaryDirectory(prefix="native-", dir=self.root) as tmp:
            workspace = Path(tmp)
            snapshot, out = workspace / "snapshot", workspace / "fresh"
            snapshot.mkdir(mode=0o700)
            for name in INPUTS & captured.keys():
                (snapshot / name).write_bytes(captured[name])
            status = self.run(snapshot, out, workspace)
            require(status == (0 if saved["outcome"] == "pass" else 1), "Fresh native exit differs")
            report = json_value(read(out / "report.json"))
            require(report["replay"] == str(snapshot) and report["previous_identity"] ==
                    json_value(captured["retained.json"]), "Fresh replay identity differs")
            fresh = verify(lambda name: read(out / name), self.lock, case, semantic, selected)
            require(fresh == saved, "Fresh private result differs")
            return fresh

    def run(self, snapshot, out, workspace):
        b = self.lock["budgets"]
        argv = [str(self.tools["compiler_lab"]), "native-candidate", "--replay", str(snapshot), "--out", str(out),
                "--isolation", self.lock["host"]["isolation"], "--assembler", str(self.tools["assembler"]),
                "--objdump", str(self.tools["objdump"]), "--timeout-ms", str(b["timeout_ms"]),
                "--max-storage-mib", str(b["max_storage_mib"]), "--min-free-mib", str(b["min_free_mib"]),
                "--max-steps", str(b["max_steps"])]
        if self.proofs_root is not None:
            argv += ["--proofs-root", str(self.proofs_root)]
        env = {"PATH": "/usr/bin:/bin:/nix/var/nix/profiles/default/bin", "HOME": str(workspace),
               "TMPDIR": str(workspace), "LANG": "C", "LC_ALL": "C",
               "NIX_CONFIG": "substituters =\nbuilders =\nconnect-timeout = 1\nflake-registry =\n"}
        with subprocess.Popen(argv, cwd=workspace, env=env, start_new_session=True, stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
            try:
                return child.wait(timeout=b["wall_seconds"])
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                raise

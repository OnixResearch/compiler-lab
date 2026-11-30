"""Controls with synthetic Git objects and a local stand-in for the pinned CLI."""

import copy
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import replay


SECRET = "never-export-synthetic-private-text"
CONTROL_NAMES = ["wrong-result", "unexpected-axiom", "changed-claim"]
PROOF_ID = "a" * 64
CLI = r'''
import argparse, hashlib, json, os, sys
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("command", choices=["native-candidate"])
for flag in ("replay", "out", "assembler", "objdump", "proofs-root", "supplement"):
    parser.add_argument("--" + flag, type=Path)
for flag in ("isolation", "timeout-ms", "max-storage-mib", "min-free-mib", "max-steps"):
    parser.add_argument("--" + flag)
args = parser.parse_args()
assert args.isolation == "darwin" and not args.out.exists()
assert args.replay.parent == args.out.parent and args.replay != args.out
assert "MODEL_API_KEY" not in os.environ
assert "substituters =\n" in os.environ["NIX_CONFIG"]
assert not (args.replay / "comparison-run.json").exists()
assert not (args.replay / "generation-metadata.json").exists()
if args.proofs_root is not None:
    cache = Path(os.environ["XDG_CACHE_HOME"]) / "nix/fetcher-cache-v1.sqlite"
    assert cache.read_bytes() == b"synthetic offline fetcher cache"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def write(path, value):
    dst = args.out / path
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text(json.dumps(value))


def process(sequence, label, exit_code=0, stderr=""):
    write(f"commands/{sequence:06d}-{label}/process.json", {
        "status": "success" if exit_code == 0 else "failure", "exit_code": exit_code, "stderr": stderr,
    })


args.out.mkdir()
source = (args.replay / "candidate.s").read_bytes()
case_bytes = (args.replay / "case.json").read_bytes()
case = json.loads(case_bytes)
retained = json.loads((args.replay / "retained.json").read_bytes())
(args.out / "candidate.s").write_bytes(source)
(args.out / "case-original.json").write_bytes(case_bytes)
write("case.json", case)
process(0, "compiler-identity")
report = {"schema": 1, "kind": "native_candidate", "replay": str(args.replay),
          "generation_metadata_trusted": False, "reference": "valid", "profile": retained["profile"],
          "semantic_identity": retained["semantic_identity"], "assembly_sha256": sha(source),
          "previous_identity": retained, "accepted_artifacts": 0, "agreement": False,
          "proof": {"outcome": "unproved"}, "detail": "never-export-synthetic-private-text",
          "tools": {"compiler_lab_executable_sha256": sha(Path(__file__).read_bytes()),
                    "executable_sha256": sha(args.assembler.read_bytes()),
                    "inspection": {"sha256": sha(args.objdump.read_bytes())}}}
mode = case.get("control")
positive = (args.replay / "final.bin").is_file()
if positive:
    assert args.proofs_root.is_dir() and args.max_steps == "4096"
    assert args.supplement.read_bytes() == b'{"actions":[]}'
    artifact = (args.replay / "final.bin").read_bytes()
    if mode == "changed_artifact":
        artifact += b"!"
    (args.out / "final.bin").write_bytes(artifact)
    process(1, "assembly")
    controls = ["wrong-result", "unexpected-axiom", "changed-claim"]
    if mode == "missing_control":
        controls.pop()
    identity = "a" * 64
    proof = {"outcome": "pass", "kernel_runs": 2, "identity": identity, "supplement_applied": True,
             "machine_proof": "aarch64-symbolic-execution",
             "controls": [{"name": name, "rejected": True} for name in controls]}
    report.update(passed=True, outcome="pass", execution={"status": "success", "exit_code": 0},
                  accepted_artifacts=1, agreement=True, bytes_sha256=sha(artifact), proof=proof)
    checker = {"nix": str(args.out.parent / "bin/nix"), "kernel_binary_blake3": "synthetic"}
    if mode == "changed_checker":
        checker["kernel_binary_blake3"] = "changed"
    write("checker-identity.json", checker)
    write("external-proof/proof-identity.json", {
        "schema": 2, "identity": identity, "checker_identity": checker, "case": case, "max_steps": 4096,
        "claim": "universal-lab-eval-result-termination-abi-event-memory-v2",
        "artifact": {"target": "aarch64-apple-darwin", "call_convention": "apple_aarch64", "bytes": list(artifact)},
    })
    (args.out / "external-proof/artifact.bin").write_bytes(artifact)
    for step, round_name in enumerate(("initial", "independent-recheck"), 2):
        if mode == "missing_kernel" and step == 3:
            break
        process(step, f"external-proof_{round_name}")
        log = args.out / "external-proof" / round_name / "kernel.stdout"
        log.parent.mkdir()
        log.write_text(f"COMPILER_LAB_KERNEL_ACCEPT:{identity}\n")
else:
    assert args.proofs_root is None and args.max_steps is None and args.supplement is None
    report.update(passed=False, outcome="malformed_assembly")
    if mode == "wrong_verdict":
        report["outcome"] = "unsupported_artifact"
    if mode == "runtime_missing_tool":
        report["outcome"] = "toolchain_unavailable"
    detail = f"{args.out / 'candidate.s'}:1:2: error: synthetic diagnostic"
    if mode == "sandbox_failed":
        detail = "sandbox-exec: failed to initialize"
    process(1, "assembly", 1, detail)
write("report.json", report)
sys.exit(0 if positive else 1)
'''


class ReplayTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.checkout = self.root / "historical"
        self.checkout.mkdir()
        self.inputs = self.root / "restricted"
        self.inputs.mkdir()
        self.rows = {
            "positive": {"verdict": "accepted", "proof_identity": "historical-only", "prompt": SECRET},
            "negative": {"verdict": "rejected", "phase": "assembly", "prompt": SECRET},
        }
        self.git("init", "-q")
        pins = {name: self.put(self.checkout / name, self.rows if name == "acceptance.json" else {"private": SECRET})
                for name in replay.CHECKOUT_FILES}
        self.git("add", *replay.CHECKOUT_FILES)
        tree = self.git("write-tree").decode().strip()
        revision = self.git("commit-tree", tree, "-m", "Synthetic receipt").decode().strip()
        self.git("update-ref", "HEAD", revision)
        self.patch(replay, "REVISION", revision)
        self.patch(replay, "RECEIPT_SHA256", pins["acceptance.json"])
        self.patch(replay, "host_available", lambda isolation: isolation == "darwin")
        self.manifest = {"schema": 1, "checkout": {"revision": revision, "files": pins}, "cases": {},
                         "export": sorted(replay.EXPORT_FIELDS)}
        self.cli = self.executable("tools/compiler-lab", f"#!{sys.executable}\n{CLI}".encode())
        self.nix = self.executable("tools/nix", b"Synthetic Nix executable")
        store = self.root / "store"
        self.patch(replay, "NIX_STORE", store)
        checker = store / "synthetic-checker"
        self.executable(checker / "bin/kernel", b"Synthetic kernel launcher")
        self.executable(checker / "hol/ocaml-hol", b"Synthetic kernel executable")
        proof_root = self.inputs / "proof"
        proof_files = {"setup.json": self.put(proof_root / "setup.json", {
            "checker": str(checker), "schema": 2, "proof_accepted": False, "nixpkgs": replay.NIXPKGS,
        })}
        cache = "cache/nix/fetcher-cache-v1.sqlite"
        proof_files[cache] = self.put(proof_root / cache, b"synthetic offline fetcher cache")
        archives = {name: self.put(proof_root / name, b"synthetic archive") for name in replay.PROOF_ARCHIVES}
        self.patch(replay, "PROOF_ARCHIVES", archives)
        proof_files.update(archives)
        sources = sorted(replay.PROOF_SOURCE_DIRS)
        for name in sources:
            (proof_root / name).mkdir()
        (proof_root / "checker").symlink_to(checker, target_is_directory=True)
        proof = {"claim": replay.CLAIM, "machine_proof": "aarch64-symbolic-execution", "max_steps": 4096,
                 "root": "proof", "files": proof_files, "source_dirs": sources,
                 "checker_identity_sha256": replay.checker_digest({"kernel_binary_blake3": "synthetic"}),
                 "controls": CONTROL_NAMES,
                 "supplement": {"path": "supplement.json", "sha256": self.put(self.inputs / "supplement.json", b'{"actions":[]}')}}
        tools = {"compiler_lab": self.cli}
        for name in ("sandbox-exec", "assembler", "objdump"):
            tools[name] = self.executable(f"tools/{name}", b"Synthetic tool " + name.encode())
        for name, (stage, verdict) in replay.CASES.items():
            positive = name == "qwen"
            bundle = self.inputs / name
            files = {"candidate.s": self.put(bundle / "candidate.s", f"synthetic {name}".encode()),
                     "case.json": self.put(bundle / "case.json", {"case": name, "restricted": SECRET})}
            if positive:
                files["final.bin"] = self.put(bundle / "final.bin", b"\x00\x01\x02\x03")
            identity = {"profile": "scalar-u64-aarch64-v1", "case_sha256": files["case.json"],
                        "semantic_identity": "b" * 64, "assembly_sha256": files["candidate.s"],
                        "artifact_sha256": files.get("final.bin")}
            retained = {key: val for key, val in identity.items() if key != "artifact_sha256"}
            retained["schema"] = 1
            if positive:
                retained["bytes_sha256"] = files["final.bin"]
            files["retained.json"] = self.put(bundle / "retained.json", retained)
            row = "positive" if positive else "negative"
            self.manifest["cases"][name] = {
                "row": {"pointer": f"/{row}", "sha256": replay.json_digest(self.rows[row]),
                        "stage": stage, "verdict": verdict},
                "bundle": {"root": name, "files": files}, "identity": identity,
                "command": {"selection": replay.COMMAND, "isolation": "darwin", "target": replay.TARGETS["darwin"],
                            "timeout_ms": 1000, "wall_seconds": 10, "max_storage_mib": 128, "min_free_mib": 0},
                "tools": {**tools, "nix": self.nix} if positive else tools.copy(),
                "proof": proof if positive else None,
                "prerequisites": {"abi.json": self.put(self.inputs / "abi.json", {"abi": "apple_aarch64"})},
            }
        self.counter = 0

    def patch(self, target, name, value):
        patcher = patch.object(target, name, value)
        patcher.start()
        self.addCleanup(patcher.stop)

    def git(self, *args):
        env = {"PATH": os.defpath, "HOME": str(self.root), "GIT_CONFIG_NOSYSTEM": "1",
               "GIT_AUTHOR_NAME": "Synthetic", "GIT_AUTHOR_EMAIL": "synthetic@example.invalid",
               "GIT_COMMITTER_NAME": "Synthetic", "GIT_COMMITTER_EMAIL": "synthetic@example.invalid"}
        return subprocess.check_output(["git", "-C", str(self.checkout), *args], env=env)

    @staticmethod
    def put(path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        data = value if isinstance(value, bytes) else json.dumps(value).encode()
        path.write_bytes(data)
        return replay.digest(data)

    def executable(self, path, body):
        path = self.root / path
        checksum = self.put(path, body)
        path.chmod(0o700)
        return {"path": str(path), "sha256": checksum}

    def run_local(self, execute=True, export=True, manifest_pin=None, out=None):
        self.counter += 1
        manifest = self.root / "manifest.json"
        pin = self.put(manifest, self.manifest)
        out = out or self.root / f"run-{self.counter}"
        args = ["--checkout", str(self.checkout), "--inputs", str(self.inputs), "--manifest", str(manifest),
                "--manifest-sha256", manifest_pin or pin, "--out", str(out)]
        if execute:
            args += ["--execute", "--offline-host"]
        if export:
            args.append("--local-export")
        with patch.dict(os.environ, {"MODEL_API_KEY": SECRET}):
            code = replay.main(args)
        return code, out

    def record(self, out, case):
        return json.loads((out / case / "record.json").read_bytes())

    def set_control(self, name, control):
        path = self.inputs / name / "case.json"
        case = self.manifest["cases"][name]
        case["bundle"]["files"]["case.json"] = self.put(path, {"case": name, "control": control})
        case["identity"]["case_sha256"] = case["bundle"]["files"]["case.json"]
        retained = self.inputs / name / "retained.json"
        doc = json.loads(retained.read_bytes())
        doc["case_sha256"] = case["identity"]["case_sha256"]
        case["bundle"]["files"]["retained.json"] = self.put(retained, doc)

    def test_pinned_pair_and_disclosure(self):
        # Extra files must not select another CLI command or carry model metadata.
        self.put(self.inputs / "qwen/comparison-run.json", {"private": SECRET})
        self.put(self.inputs / "qwen/generation-metadata.json", {"private": SECRET})
        code, out = self.run_local()
        self.assertEqual(code, 0)
        positive = self.record(out, "qwen")
        negative = self.record(out, "diffusiongemma")
        self.assertEqual(positive["status"], "reproduced")
        self.assertEqual(positive["fresh"], {"stage": "proof", "verdict": "pass", "proof_identity": PROOF_ID})
        self.assertEqual(positive["historical"]["receipt_row"], self.rows["positive"])
        self.assertEqual(negative["status"], "reproduced")
        self.assertEqual(negative["fresh"], {"stage": "assembly", "verdict": "malformed_assembly"})
        self.assertEqual(negative["exit_code"], 1)
        export = (out / "export.json").read_text()
        self.assertEqual(set(json.loads(export)), {"schema", "receipt", "cases"})
        self.assertEqual(set(json.loads(export)["cases"]["qwen"]), {"historical", "fresh", "status"})
        for restricted in (SECRET, str(self.root), "candidate.s", "checker", PROOF_ID, "historical-only"):
            self.assertNotIn(restricted, export)
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE((out / "qwen/record.json").stat().st_mode), 0o600)
        self.assertEqual(self.run_local(out=out)[0], 2)

    def test_inventory_never_runs_the_cli(self):
        self.manifest["export"] = ["status"]
        with patch.object(replay, "run_cli", side_effect=AssertionError("unexpected launch")):
            code, out = self.run_local(execute=False)
        self.assertEqual(code, 0)
        for name in replay.CASES:
            self.assertIsNone(self.record(out, name)["fresh"])
            self.assertFalse((out / name / "fresh").exists())
        self.assertEqual(json.loads((out / "export.json").read_bytes()),
                         {"schema": 1, "cases": {name: {"status": "ready"} for name in replay.CASES}})

    def test_missing_bundle_and_changed_case_are_separate_from_verdicts(self):
        (self.inputs / "qwen/final.bin").unlink()
        self.put(self.inputs / "diffusiongemma/case.json", {"case": "different"})
        code, out = self.run_local()
        self.assertEqual(code, 1)
        for name, path, state in (("qwen", "qwen/final.bin", "missing"),
                                  ("diffusiongemma", "diffusiongemma/case.json", "changed")):
            row = self.record(out, name)
            self.assertEqual(row["status"], "inputs_blocked")
            self.assertIn({"input": path, "state": state}, row["input_issues"])
            self.assertIsNotNone(row["historical"])
            self.assertIsNone(row["fresh"])
            self.assertFalse((out / name / "invocation.json").exists())

    def test_rehashed_retained_json_cannot_replace_expected_identity(self):
        negative = self.manifest["cases"]["diffusiongemma"]
        path = self.inputs / "diffusiongemma/retained.json"
        retained = json.loads(path.read_bytes())
        retained["semantic_identity"] = "c" * 64
        negative["bundle"]["files"]["retained.json"] = self.put(path, retained)
        code, out = self.run_local()
        self.assertEqual(code, 1)
        self.assertEqual(self.record(out, "qwen")["status"], "reproduced")
        self.assertIn({"input": "retained_identity", "state": "changed"},
                      self.record(out, "diffusiongemma")["input_issues"])

    def test_missing_checker_does_not_reproduce_rejection(self):
        missing = self.executable("tools/missing-cli", self.cli_path().read_bytes())
        self.manifest["cases"]["diffusiongemma"]["tools"]["compiler_lab"] = missing
        Path(missing["path"]).unlink()
        code, out = self.run_local()
        self.assertEqual(code, 1)
        row = self.record(out, "diffusiongemma")
        self.assertEqual(row["status"], "inputs_blocked")
        self.assertIsNone(row["fresh"])
        self.assertIn({"input": "tool:compiler_lab", "state": "missing"}, row["input_issues"])

    def cli_path(self):
        return Path(self.cli["path"])

    def test_changed_tool_and_missing_proof_closure(self):
        (self.inputs / "proof/checker").unlink()
        path = Path(self.manifest["cases"]["qwen"]["tools"]["assembler"]["path"])
        path.write_bytes(b"changed executable")
        code, out = self.run_local()
        self.assertEqual(code, 1)
        issues = self.record(out, "qwen")["input_issues"]
        self.assertIn({"input": "proof_checker_closure", "state": "missing"}, issues)
        self.assertIn({"input": "tool:assembler", "state": "changed"}, issues)

    def test_fresh_assembly_controls(self):
        for mode, status in (("wrong_verdict", "different_verdict"), ("sandbox_failed", "evidence_mismatch"),
                             ("runtime_missing_tool", "execution_unavailable")):
            with self.subTest(mode=mode):
                self.set_control("diffusiongemma", mode)
                code, out = self.run_local()
                self.assertEqual(code, 1)
                row = self.record(out, "diffusiongemma")
                self.assertEqual(row["status"], status)
                self.assertEqual(row["fresh"]["stage"], "artifact_admission" if mode == "wrong_verdict" else None)
                exported = json.loads((out / "export.json").read_bytes())["cases"]["diffusiongemma"]
                self.assertNotIn("fresh", exported)
                self.assertEqual(row["historical"]["receipt_row"], self.rows["negative"])

    def test_fresh_proof_controls(self):
        for mode, status in (("changed_artifact", "fresh_identity_mismatch"),
                             ("missing_control", "evidence_mismatch"), ("missing_kernel", "evidence_mismatch"),
                             ("changed_checker", "evidence_mismatch")):
            with self.subTest(mode=mode):
                self.set_control("qwen", mode)
                code, out = self.run_local()
                self.assertEqual(code, 1)
                row = self.record(out, "qwen")
                self.assertEqual(row["status"], status)
                self.assertNotIn("proof_identity", row["fresh"])
                self.assertIsNone(row["fresh"]["stage"])

    def test_receipt_bytes_and_git_revision(self):
        self.put(self.checkout / "acceptance.json", {"changed": self.rows})
        code, out = self.run_local()
        self.assertEqual(code, 1)
        inventory = json.loads((out / "inventory.json").read_bytes())
        self.assertFalse(inventory["receipt_verified"])
        self.assertEqual(inventory["checkout_issues"], [{"input": "acceptance.json", "state": "changed"}])
        self.git("update-ref", "HEAD", self.git("commit-tree", self.git("write-tree").decode().strip(),
                                                "-m", "Wrong revision").decode().strip())
        code, out = self.run_local()
        self.assertEqual(code, 1)
        self.assertEqual(json.loads((out / "inventory.json").read_bytes())["checkout_issues"],
                         [{"input": "checkout_revision", "state": "changed"}])

    def test_external_manifest_pin_and_schema_gates(self):
        self.assertEqual(self.run_local(manifest_pin="0" * 64)[0], 2)
        original = copy.deepcopy(self.manifest)
        for reject in (
            lambda value: value["export"].append("stderr"),
            lambda value: value["checkout"]["files"].update({"acceptance.json": "0" * 64}),
            lambda value: value["cases"]["qwen"]["command"].update({"selection": "run-shell"}),
            lambda value: value["cases"]["qwen"]["proof"].update({"claim": "different"}),
            lambda value: value["cases"]["qwen"]["bundle"].update({"root": "../escape"}),
        ):
            self.manifest = copy.deepcopy(original)
            reject(self.manifest)
            code, out = self.run_local()
            self.assertEqual(code, 2)
            self.assertFalse(out.exists())

    def test_unavailable_isolation_host(self):
        with patch.object(replay, "host_available", return_value=False):
            code, out = self.run_local(export=False)
        self.assertEqual(code, 1)
        self.assertFalse((out / "export.json").exists())
        for name in replay.CASES:
            row = self.record(out, name)
            self.assertIsNone(row["fresh"])
            self.assertEqual(row["input_issues"], [{"input": "isolation_host", "state": "unavailable"}])


if __name__ == "__main__":
    unittest.main()

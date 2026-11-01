"""Check scalar-domain evidence with explicit synthetic process records."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
EXTENSION = ROOT / "extensions" / "determinism"


def module(name, path):
    specification = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(specification)
    specification.loader.exec_module(value)
    return value


domain = module("determinism_consumer", EXTENSION / "consume.py")
reference = module("determinism_reference", EXTENSION / "reference.py")


def configuration(fault=False):
    return {"compilers": {language: f"/absent-synthetic-{language}" for language in domain.LANGUAGES},
            "fault_shift": fault, "timeout_ms": 1000, "max_bytes": 64 * 1024 * 1024, "min_free_bytes": 0}


def synthetic_execute(mode="pass"):
    """Create evidence fixtures, not native compiler observations."""
    def execute(session, name, command):
        inputs = domain.load(session.root / "inputs.json")["inputs"]
        values = [reference.CONTRACTS[row["contract"]](*row["arguments"]) for row in inputs]
        stdout = "synthetic tool identity\n"
        status, exit_code = "success", 0
        host = domain.host_assumptions()
        if name == "reference":
            stdout = "".join(f"{value}\n" for value in values)
            if mode == "reference_failure":
                status, exit_code = "failure", 1
            elif mode == "reference_malformed":
                stdout = "invalid\n"
        elif name == "rust-version":
            stdout = f"synthetic rustc\nhost: {host['arch']}-unknown-{host['system']}\n"
        elif name == "c-target":
            stdout = f"{host['arch']}-unknown-{host['system']}\n"
        elif name == "go-target":
            stdout = json.dumps({"GOOS": host["system"], "GOARCH": "arm64" if host["arch"] == "aarch64" else "amd64"}) + "\n"
        elif name.endswith("-compile"):
            language = name.split("-")[0]
            (session.root / f"{language}.bin").write_bytes(b"synthetic artifact, not a native executable\n")
        elif name.endswith("-execute"):
            language = name.split("-")[0]
            if language == "rust" and session.config["fault_shift"]:
                values = [row["arguments"][0] >> (row["arguments"][1] & 63)
                          if row["contract"] == "signed-scale" else value for row, value in zip(inputs, values)]
            stdout = "".join(f"{value}\n" for value in values)
            if language == "c":
                if mode == "malformed":
                    stdout = "not-a-word\n" + stdout
                elif mode == "partial":
                    stdout = stdout.split("\n", 1)[1]
                elif mode in ("timeout", "storage_limit", "output_limit"):
                    status, exit_code = mode, -9
        if name.startswith("go-") and mode == "unavailable":
            status, exit_code, stdout = "unavailable", None, ""
        record = {"name": name, "command": [str(part) for part in command], "cwd": str(session.root),
                  "environment": dict(session.environment), "status": status, "exit_code": exit_code,
                  "stdout": stdout, "stderr": "", "elapsed_ms": 0,
                  "stdout_path": f"commands/{name}.stdout", "stderr_path": f"commands/{name}.stderr"}
        (session.root / record["stdout_path"]).write_text(stdout, encoding="utf-8")
        (session.root / record["stderr_path"]).write_text("", encoding="utf-8")
        domain.save(session.root / "commands" / f"{name}.json", record)
        return record
    return execute


class DomainEvidenceTests(unittest.TestCase):
    def fixture(self, parent, mode="pass", fault=False):
        output = Path(parent) / "evidence"
        with patch.object(domain.Session, "execute", synthetic_execute(mode)):
            report = domain.run(output, configuration(fault))
        return output, report

    def test_reference_anchors_and_boundary_input_order(self):
        self.assertEqual(reference.signed_scale(1 << 63, 1), 13835058055282163712)
        self.assertEqual(reference.signed_scale((1 << 64) - 1, 63), (1 << 64) - 1)
        self.assertEqual(reference.signed_scale(1 << 63, 64), 1 << 63)
        self.assertEqual(reference.mix64(1, 0), 6238072747940578789)
        self.assertEqual(reference.mix64((1 << 64) - 1, 1), 0)
        rows = domain.inputs_from_corpus(domain.load(EXTENSION / "corpus.json"))
        self.assertEqual(len(rows), 98)
        self.assertEqual(rows[25], {"contract": "signed-scale", "arguments": [1 << 63, 1]})
        self.assertTrue({0, 1, 63, 64, 65}.issubset({row["arguments"][1] for row in rows}))

    def test_complete_synthetic_evidence_passes_cli_inspection_with_exact_words(self):
        with tempfile.TemporaryDirectory() as directory:
            output, report = self.fixture(directory)
            self.assertEqual(domain.inspect(output), "pass")
            self.assertIn((1 << 64) - 1, report["expected"])
            result = subprocess.run([sys.executable, str(EXTENSION / "consume.py"), "inspect", str(output)],
                                    capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)["outcome"], "pass")

    def test_shift_fault_retains_exact_input_and_results(self):
        with tempfile.TemporaryDirectory() as directory:
            output, report = self.fixture(directory, fault=True)
            self.assertEqual(domain.inspect(output), "non_success")
            rust = report["implementations"][0]
            self.assertEqual(rust["outcome"], "mismatch")
            self.assertEqual(rust["differences"][0], {
                "index": 25, "contract": "signed-scale", "input": [9223372036854775808, 1],
                "expected": 13835058055282163712, "actual": 4611686018427387904,
            })
            self.assertEqual([row["outcome"] for row in report["implementations"]][1:], ["pass", "pass"])
            self.assertIn("fault_shift", rust["compile_process"]["command"])

    def test_reference_failure_and_malformed_reference_cannot_pass(self):
        for mode in ("reference_failure", "reference_malformed"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                output, report = self.fixture(directory, mode)
                self.assertEqual(report["outcome"], "reference_error")
                self.assertEqual(report["implementations"], [])
                self.assertEqual(domain.inspect(output), "reference_error")

    def test_candidate_failures_remain_distinct(self):
        for mode, expected in [("unavailable", "unavailable"), ("malformed", "invalid_output"),
                               ("partial", "invalid_output"), ("timeout", "timeout"),
                               ("storage_limit", "storage_limit"), ("output_limit", "output_limit")]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                output, report = self.fixture(directory, mode)
                self.assertEqual(domain.inspect(output), "non_success")
                self.assertIn(expected, [row["outcome"] for row in report["implementations"]])
                self.assertNotEqual(report["outcome"], "pass")

    def test_partial_campaign_and_missing_companion_cannot_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            output, report = self.fixture(directory)
            report["implementations"].pop()
            report["completed_implementations"] = 2
            report["outcome"] = "incomplete"
            domain.save(output / "report.json", report)
            self.assertEqual(domain.inspect(output), "incomplete")
            (output / "contracts.c").unlink()
            with self.assertRaises(domain.EvidenceError):
                domain.inspect(output)

    def test_source_changes_unknown_schema_and_false_pass_are_rejected(self):
        for mutation in ("source", "schema", "false_pass", "missing_command", "missing_output"):
            with self.subTest(mutation=mutation), tempfile.TemporaryDirectory() as directory:
                output, report = self.fixture(directory, fault=mutation == "false_pass")
                if mutation == "source":
                    (output / "contracts.go").write_text("different source\n", encoding="utf-8")
                elif mutation == "schema":
                    report["schema"] = 2
                elif mutation == "false_pass":
                    report["implementations"][0]["outcome"] = "pass"
                    report["outcome"] = "pass"
                elif mutation == "missing_command":
                    report["files"] = [item for item in report["files"] if item["path"] != "commands/reference.json"]
                else:
                    report["files"] = [item for item in report["files"] if item["path"] != "commands/c-execute.stdout"]
                domain.save(output / "report.json", report)
                with self.assertRaises(domain.EvidenceError):
                    domain.inspect(output)


    def test_unsupported_target_is_not_a_compiler_disagreement(self):
        host = {"system": "linux", "arch": "x86_64"}
        good = {"status": "success", "exit_code": 0, "stdout": "host: aarch64-unknown-linux-gnu\n"}
        self.assertFalse(domain.target_matches("rust", [good], host))
        bad = {"status": "failure", "exit_code": 1, "stdout": "x86_64-unknown-linux-gnu\n"}
        self.assertFalse(domain.target_matches("c", [bad], host))

    def test_removed_transient_files_do_not_hide_storage_usage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "source").write_bytes(b"retained-source")
            transient = root / "temporary-object"
            transient.write_bytes(b"compiler-output")
            actual_lstat = Path.lstat

            def remove_transient(path, *args, **kwargs):
                if path == transient:
                    transient.unlink()
                return actual_lstat(path, *args, **kwargs)

            with patch.object(Path, "lstat", remove_transient):
                self.assertEqual(domain.size(root), len(b"retained-source"))

    def test_output_parser_rejects_missing_extra_or_rounded_values(self):
        for output in ("", "1", "1\n2\n", "1.0\n", "-1\n", "18446744073709551616\n", "1\r\n"):
            with self.subTest(output=output), self.assertRaises(domain.EvidenceError):
                domain.parse_values(output, 1)
        self.assertEqual(domain.parse_values("18446744073709551615\n", 1), [(1 << 64) - 1])


class DomainProcessTests(unittest.TestCase):
    def test_missing_executable_remains_unavailable(self):
        with tempfile.TemporaryDirectory() as directory:
            session = domain.Session(directory, configuration())
            result = session.execute("absent", [str(Path(directory) / "absent-tool")])
            self.assertEqual(result["status"], "unavailable")
            self.assertIsNone(result["exit_code"])

    def test_deadline_and_storage_admission_do_not_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            config = configuration()
            config["timeout_ms"] = 10
            session = domain.Session(directory, config)
            result = session.execute("deadline", [sys.executable, "-c", "import time; time.sleep(10)"])
            self.assertEqual(result["status"], "timeout")
        with tempfile.TemporaryDirectory() as directory:
            config = configuration()
            config["min_free_bytes"] = 1 << 100
            session = domain.Session(directory, config)
            result = session.execute("admission", [sys.executable, "--version"])
            self.assertEqual(result["status"], "storage_limit")
            self.assertIsNone(result["exit_code"])


if __name__ == "__main__":
    unittest.main()

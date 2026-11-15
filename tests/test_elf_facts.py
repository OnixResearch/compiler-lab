"""Check real ELF facts, stale evidence, bounded results, and independent replay."""

import copy
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "target/debug/compiler-lab"
CLANG = os.environ.get("ELF_FACTS_CLANG")
LLD = os.environ.get("ELF_FACTS_LLD")
READELF = os.environ.get("ELF_FACTS_READELF")
TOOLS = os.name == "posix" and LAB.is_file() and all(
    value and Path(value).is_file() for value in (CLANG, LLD, READELF)
)


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


@unittest.skipUnless(TOOLS, "The pinned ELF fixture tools are absent.")
class ElfFactReceiptTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory(prefix="compiler-lab-elf-facts-test-")
        cls.addClassCleanup(cls.directory.cleanup)
        cls.work = Path(cls.directory.name)
        cls.fixture = cls.work / "fixture"
        built = subprocess.run(
            [sys.executable, ROOT / "extensions/elf_facts/build.py", "--out", cls.fixture,
             "--clang", CLANG, "--lld", LLD],
            cwd=ROOT, capture_output=True, text=True, timeout=180,
        )
        if built.returncode:
            raise AssertionError(built.stdout + built.stderr)
        cls.inventory = load(cls.fixture / "inventory.json")
        cls.fresh = cls.work / "fresh"
        process = cls.capture(cls.inventory, cls.fresh)
        if process.returncode:
            raise AssertionError(process.stdout + process.stderr)
        cls.report = load(cls.fresh / "report.json")

    @classmethod
    def capture(cls, inventory, out, readelf=READELF):
        request = copy.deepcopy(inventory)
        for item in request["inputs"]:
            if not Path(item["path"]).is_absolute():
                item["path"] = str(cls.fixture / item["path"])
        path = out.with_suffix(".request.json")
        save(path, request)
        return subprocess.run(
            [LAB, "validate", "elf-facts", "--request", path,
             "--readelf", readelf, "--min-free-mib", "128", "--out", out],
            cwd=ROOT, capture_output=True, text=True, timeout=180,
        )

    @classmethod
    def replay(cls, previous, out, *extra):
        return subprocess.run(
            [LAB, "validate", "elf-facts", "--replay", previous,
             "--min-free-mib", "128", "--out", out, *extra],
            cwd=ROOT, capture_output=True, text=True, timeout=180,
        )

    def test_real_duplicate_versions_are_name_matches_not_loader_bindings(self):
        report = self.report
        self.assertEqual((report["outcome"], report["complete"]), ("pass", True))
        providers = next(row["rows"] for row in report["queries"] if row["id"] == "candidate-providers")
        self.assertEqual(
            {(row["import_locator"], row["provider_locator"]) for row in providers},
            {("workload", "provider-a"), ("workload", "provider-b")},
        )
        for row in providers:
            self.assertEqual(row["import_symbol"]["name"], "clab_provider")
            self.assertEqual(row["provider_symbol"]["version"], "CLAB_1.0")
            self.assertEqual(row["version_status"], "equal")
            self.assertEqual(row["runtime_binding"], "not-observed")
            self.assertEqual(row["abi_compatibility"], "not-established")
        workload = next(row for row in report["inputs"] if row["locator"] == "workload")
        self.assertEqual(workload["facts"]["interpreter"], "/lib/ld-linux-aarch64.so.1")
        self.assertEqual(sorted(workload["independent_facts"]["needed"]), ["libprovider-a.so", "libprovider-b.so"])
        relocatable = next(row for row in report["inputs"] if row["locator"] == "relocatable")
        symbols = {row["index"]: row for row in relocatable["facts"]["symbols"] if row["table"] == "static"}
        self.assertEqual(
            {row["target_section_index"] for row in relocatable["facts"]["relocations"]},
            {row["section_index"] for row in symbols.values()
             if row["name"] in ("clab_relocation_probe", "clab_provider_address")},
        )
        for row in relocatable["facts"]["relocations"]:
            self.assertEqual(symbols[row["symbol_index"]]["name"], "clab_provider")
            self.assertTrue(symbols[row["symbol_index"]]["undefined"])
        self.assertFalse(report["runtime_closure_complete"])
        self.assertFalse(report["runtime_bindings"]["observed"])
        self.assertEqual(report["runtime_bindings"]["outcome"], "unavailable")

    def test_dotted_locators_preserve_provider_matches_and_replay(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            work = Path(directory)
            request = copy.deepcopy(self.inventory)
            next(row for row in request["inputs"] if row["locator"] == "provider-a")["locator"] = "libprovider-a.so"
            process = self.capture(request, work / "fresh")
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            report = load(work / "fresh/report.json")
            providers = next(row["rows"] for row in report["queries"] if row["id"] == "candidate-providers")
            self.assertEqual(
                {row["provider_locator"] for row in providers},
                {"libprovider-a.so", "provider-b"},
            )
            process = self.replay(work / "fresh", work / "replay")
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            self.assertEqual(load(work / "replay/report.json")["queries"], report["queries"])

    def test_inventory_work_limit_stops_before_all_inputs_complete(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            request = copy.deepcopy(self.inventory)
            request["limits"] = copy.deepcopy(self.report["request"]["limits"])
            request["limits"]["max_work"] = 2000
            out = Path(directory) / "out"
            process = self.capture(request, out)
            self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
            report = load(out / "report.json")
            work = sum(row["facts"]["work"] for row in report["inputs"] if row["facts"])
            self.assertLessEqual(work, request["limits"]["max_work"])
            self.assertEqual(report["outcome"], "unverified")
            self.assertFalse(report["complete"])
            self.assertFalse(report["passed"])

    def test_missing_command_archives_and_conflicting_transcripts_refuse_replay(self):
        for change in ("missing-commands", "conflicting-process"):
            with self.subTest(change=change), tempfile.TemporaryDirectory(dir=self.work) as directory:
                work = Path(directory)
                previous = work / "previous"
                shutil.copytree(self.fresh, previous)
                report = load(previous / "report.json")
                if change == "missing-commands":
                    report["receipts"] = {
                        path: artifact for path, artifact in report["receipts"].items()
                        if not path.startswith("commands/")
                    }
                    shutil.rmtree(previous / "commands")
                else:
                    report["inputs"][0]["producer_process"]["stdout"] = "contradictory transcript\n"
                save(previous / "report.json", report)
                process = self.replay(previous, work / "out")
                self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
                result = load(work / "out/report.json")
                self.assertFalse(result["complete"])
                self.assertFalse(result["passed"])
                self.assertFalse((work / "out/commands").exists())

    def test_relocated_bundle_replays_without_original_paths_or_prior_bundle(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            work = Path(directory)
            copied = work / "relocated"
            shutil.copytree(self.fresh, copied)
            process = self.replay(copied, work / "replay")
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            first = load(work / "replay/report.json")
            self.assertEqual(first["queries"], self.report["queries"])
            self.assertEqual(first["binding_blake3"], self.report["binding_blake3"])
            self.assertEqual(first["replay_identity"], "pass")
            shutil.rmtree(copied)
            process = self.replay(work / "replay", work / "replay-again")
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            current = load(work / "replay-again/report.json")
            self.assertEqual(current["queries"], self.report["queries"])
            self.assertEqual(current["replay_identity"], "pass")

    def test_binary_query_producer_schema_and_scope_substitution_cannot_reuse_receipt(self):
        def changed_binary(bundle, report):
            path = bundle / report["inputs"][0]["input"]["path"]
            data = bytearray(path.read_bytes())
            data[-1] ^= 1
            path.write_bytes(data)

        def changed_query(bundle, report):
            report["queries"][0]["definition"] += " "

        def changed_producer(bundle, report):
            report["producer"]["sources"]["extract.rs"] = "0" * 64

        def changed_schema(bundle, report):
            report["schema"] += 1

        def changed_scope(bundle, report):
            report["scope"] = "runtime bindings and ABI acceptance"

        for name, change in (
            ("binary", changed_binary), ("query", changed_query),
            ("producer", changed_producer), ("schema", changed_schema),
            ("scope", changed_scope),
        ):
            with self.subTest(change=name), tempfile.TemporaryDirectory(dir=self.work) as directory:
                work = Path(directory)
                bundle = work / "bundle"
                shutil.copytree(self.fresh, bundle)
                report = load(bundle / "report.json")
                change(bundle, report)
                save(bundle / "report.json", report)
                process = self.replay(bundle, work / "out")
                self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
                result = load(work / "out/report.json")
                self.assertFalse(result["complete"])
                self.assertFalse(result["passed"])

    def test_missing_and_truncated_inputs_remain_distinct_nonaccepting_observations(self):
        for name, source, outcome in (
            ("missing", self.work / "absent.elf", "unavailable"),
            ("truncated", self.work / "truncated.elf", "fail"),
        ):
            with self.subTest(input=name), tempfile.TemporaryDirectory(dir=self.work) as directory:
                if name == "truncated":
                    source.write_bytes((self.fixture / "workload.elf").read_bytes()[:20])
                request = copy.deepcopy(self.inventory)
                request["inputs"][0]["path"] = str(source)
                out = Path(directory) / "out"
                process = self.capture(request, out)
                self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
                report = load(out / "report.json")
                self.assertEqual(report["outcome"], outcome)
                self.assertFalse(report["complete"])
                self.assertFalse(report["passed"])

    def test_missing_tool_and_required_runtime_observation_cannot_pass(self):
        for name in ("missing-tool", "runtime-required"):
            with self.subTest(boundary=name), tempfile.TemporaryDirectory(dir=self.work) as directory:
                request = copy.deepcopy(self.inventory)
                if name == "runtime-required":
                    request["runtime_bindings"] = "required"
                out = Path(directory) / "out"
                tool = str(Path(directory) / "absent-readelf") if name == "missing-tool" else READELF
                process = self.capture(request, out, readelf=tool)
                self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
                report = load(out / "report.json")
                self.assertEqual(report["outcome"], "unavailable")
                self.assertFalse(report["complete"])
                self.assertFalse(report["runtime_bindings"]["observed"])

    def test_parser_count_and_work_exhaustion_cannot_be_empty_success(self):
        for field in ("max_files", "max_file_bytes", "max_total_bytes", "max_sections", "max_symbols", "max_relocations", "max_work"):
            with self.subTest(limit=field), tempfile.TemporaryDirectory(dir=self.work) as directory:
                request = copy.deepcopy(self.inventory)
                request["limits"] = copy.deepcopy(self.report["request"]["limits"])
                request["limits"][field] = 1
                if field == "max_total_bytes":
                    bound = max((self.fixture / row["path"]).stat().st_size
                                for row in self.inventory["inputs"])
                    request["limits"]["max_file_bytes"] = bound
                    request["limits"]["max_total_bytes"] = bound
                out = Path(directory) / "out"
                process = self.capture(request, out)
                self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
                report = load(out / "report.json")
                self.assertEqual(report["outcome"], "unverified")
                self.assertFalse(report["complete"])
                self.assertFalse(report["passed"])

    def test_small_output_limit_retains_a_bounded_incomplete_report(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            request = copy.deepcopy(self.inventory)
            request["limits"] = copy.deepcopy(self.report["request"]["limits"])
            request["limits"]["max_output_bytes"] = 1024
            out = Path(directory) / "out"
            process = self.capture(request, out)
            self.assertEqual(process.returncode, 1, process.stdout + process.stderr)
            report = load(out / "report.json")
            self.assertEqual(report["outcome"], "unverified")
            self.assertFalse(report["complete"])
            self.assertFalse(report["passed"])
            self.assertLessEqual((out / "report.json").stat().st_size, 1024)

    def test_changed_independent_tool_fails_before_replay_execution(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            work = Path(directory)
            changed = work / "readelf"
            shutil.copy2(READELF, changed)
            changed.chmod(0o755)
            with changed.open("ab") as output:
                output.write(b"changed-producer-identity")
            process = self.replay(self.fresh, work / "out", "--readelf", changed)
            self.assertNotEqual(process.returncode, 0, process.stdout + process.stderr)
            report = load(work / "out/report.json")
            self.assertFalse(report["complete"])
            self.assertIn("independent parser differs", report["detail"])
            self.assertFalse((work / "out/commands").exists())

    def test_inventory_and_query_order_do_not_change_observations(self):
        with tempfile.TemporaryDirectory(dir=self.work) as directory:
            request = copy.deepcopy(self.inventory)
            request["inputs"].reverse()
            request["queries"].reverse()
            out = Path(directory) / "out"
            process = self.capture(request, out)
            self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
            report = load(out / "report.json")
            self.assertEqual(report["queries"], self.report["queries"])
            self.assertEqual(report["binding_blake3"], self.report["binding_blake3"])


if __name__ == "__main__":
    unittest.main()

"""Test evidence admission separately from the optional native ccache schedule."""

import copy
import importlib.util
import json
import os
from pathlib import Path
import signal
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("cache_recovery", ROOT / "extensions/cache_recovery/run.py")
cache = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cache)


def configuration():
    return {"ccache": "/absent/ccache", "ccache_sha256": "0" * 64,
            "compiler": "/absent/clang", "timeout_seconds": 2,
            "max_bytes": 32 * 1024 * 1024, "min_free_bytes": 0}


def fixture(root):
    """Create synthetic records for validator tests, not native observations."""
    root = Path(root)
    (root / "commands").mkdir()
    report = {"schema": 1, "kind": "compiler-lab-cache-recovery", "status": "pass", "config": configuration(),
              "native_observations": [], "deliberate_controls": [], "finite_models": [], "imported_traces": [],
              "identities": {"ccache_sha256": "0" * 64,
                             "source": json.loads((cache.HERE / "manifest.json").read_text())},
              "isolation": {"status": "pass", "unrelated_alive_after_cancel": True,
                            "cache_before": {"entry": "synthetic"}, "cache_after": {"entry": "synthetic"}}}
    revisions = list(cache.REVISIONS) + [("recovery", 300, 30, 3, 1000), ("cancel-recovery", 400, 40, 4, 1000)]
    for revision in revisions:
        name, *values = revision
        expected = sum(values)
        products = []
        for mode in ("retained", "fresh", "direct"):
            obj = root / (name + "-" + mode + ".o")
            binary = obj.with_suffix(".bin")
            obj.write_bytes(f"synthetic object {expected}".encode())
            binary.write_bytes(b"synthetic executable")
            product = {"status": "pass", "object_path": obj.name, "object_sha256": cache.digest(obj),
                       "binary_path": binary.name, "binary_sha256": cache.digest(binary), "stdout": f"{expected}\n"}
            for stage in ("compile", "link", "execution"):
                process = {"name": name + "-" + mode + "-" + stage,
                           "status": "success", "exit_code": 0, "stdout": f"{expected}\n" if stage == "execution" else ""}
                product[stage] = process
                cache.save(root / "commands" / (process["name"] + ".json"), process)
            products.append(product)
        hit = int(name in ("no-op", "revert"))
        after = {"direct_cache_hit": hit, "preprocessed_cache_hit": 0, "cache_miss": 1 - hit}
        report["native_observations"].append({"name": name, "expected": expected, "products": products,
                                               "metrics_before": {key: 0 for key in after},
                                               "metrics_after": after, "metrics_delta": dict(after), "status": "pass"})
    for index, name in enumerate(cache.FAULTS):
        report["deliberate_controls"].append({"name": name, "status": "detected", "product_admission": "rejected",
            "process": {"pid": 100 + index, "pgid": 100 + index, "exit_code": 0 if index == 0 else -signal.SIGKILL},
            "observation": {"pid": 100 + index, "boundary": "closed-result-before-rename",
                            "mode": "fail" if index == 0 else "hold", "temporary_sha256": "synthetic"}})
    for name in ("stale-artifact", "partial-artifact"):
        report["deliberate_controls"].append({"name": name, "status": "detected", "comparison": "rejected",
                                               "product": {"status": "non_success"}})
    report["files"] = cache.inventory(root)
    cache.save(root / "report.json", report)
    return report


class CacheRecoveryTests(unittest.TestCase):
    def test_child_process_and_evidence_exclude_parent_credentials(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.dict(os.environ, {
                "GITHUB_TOKEN": "synthetic-parent-secret",
                "CCACHE_DIR": "/unowned-cache",
                "DYLD_INSERT_LIBRARIES": "/unowned-library",
            }):
                session = cache.Session(root, configuration())
                record = session.execute("private-environment", [
                    sys.executable, "-c",
                    "import json, os\nprint(json.dumps(dict(os.environ)))",
                ])
            child = json.loads(record["stdout"])
            for name in ("GITHUB_TOKEN", "CCACHE_DIR", "DYLD_INSERT_LIBRARIES"):
                self.assertNotIn(name, child)
                self.assertNotIn(name, record["environment"])
            self.assertEqual(child["HOME"], str(root / "home"))
            self.assertEqual(child["TMPDIR"], str(root / "tmp"))
            self.assertNotIn("synthetic-parent-secret", json.dumps(record))

    def test_product_admission_needs_all_processes_and_matching_output(self):
        product = {"status": "pass", "object_sha256": "a" * 64, "stdout": "1111\n"}
        self.assertTrue(cache.compare([product] * 3, 1111))
        for changed in ({"status": "incomplete"}, {"stdout": "1110\n"}, {"object_sha256": "b" * 64}):
            bad = dict(product, **changed)
            self.assertFalse(cache.compare([bad, product, product], 1111))
        self.assertFalse(cache.compare([product] * 2, 1111))
        self.assertFalse(cache.successful({"status": "success", "exit_code": 1}))

    def test_machine_counters_are_not_elapsed_time(self):
        text = "direct_cache_hit\t2\npreprocessed_cache_hit\t1\ncache_miss\t3\n"
        self.assertEqual(cache.metrics(text)["direct_cache_hit"], 2)
        for bad in ("", "cache_miss 1\n", text + "duration fast\n", text + "internal_error -1\n"):
            with self.assertRaises(cache.Stop):
                cache.metrics(bad)

    def test_synthetic_validator_fixture(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture(directory)
            self.assertEqual(cache.validate(directory)["status"], "pass")

    def test_non_success_does_not_inherit_old_products(self):
        for status in ("incomplete", "non_success", "cancelled", "resource_stop", "unavailable"):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as directory:
                report = fixture(directory)
                report["status"] = status
                cache.save(Path(directory) / "report.json", report)
                with self.assertRaises(cache.Stop):
                    cache.validate(directory)

    def test_missing_schedules_capabilities_and_model_substitution_fail(self):
        mutations = (
            lambda report: report["native_observations"].pop(),
            lambda report: report["deliberate_controls"].pop(),
            lambda report: report["finite_models"].append({"status": "pass"}),
            lambda report: report["deliberate_controls"][1]["observation"].update(boundary="compiler-start"),
            lambda report: report["deliberate_controls"][2]["process"].update(exit_code=0),
            lambda report: report["deliberate_controls"][0].update(product_admission="pass"),
            lambda report: report["isolation"].update(unrelated_alive_after_cancel=False),
            lambda report: report["isolation"].update(cache_after={}),
            lambda report: report["identities"].update(ccache_sha256="1" * 64),
        )
        for mutate in mutations:
            with tempfile.TemporaryDirectory() as directory:
                report = fixture(directory)
                mutate(report)
                cache.save(Path(directory) / "report.json", report)
                with self.assertRaises(cache.Stop):
                    cache.validate(directory)

    def test_stale_and_partial_native_product_records_fail(self):
        for mode in ("stale", "partial", "failed-compile", "failed-execution", "false-expectation", "false-metric"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as directory:
                report = fixture(directory)
                row = report["native_observations"][-1]
                if mode == "stale":
                    row["products"][0] = copy.deepcopy(report["native_observations"][0]["products"][0])
                elif mode == "partial":
                    (Path(directory) / row["products"][0]["object_path"]).write_bytes(b"")
                elif mode == "failed-compile":
                    row["products"][0]["compile"].update(status="failure", exit_code=1)
                elif mode == "failed-execution":
                    row["products"][0]["execution"].update(status="failure", exit_code=1)
                elif mode == "false-expectation":
                    row["expected"] = 0
                else:
                    row["metrics_delta"]["cache_miss"] = 0
                cache.save(Path(directory) / "report.json", report)
                with self.assertRaises(cache.Stop):
                    cache.validate(directory)

    def test_missing_tool_retains_explicit_non_success(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "run"
            report = cache.run(root, configuration())
            self.assertEqual(report["status"], "non_success")
            self.assertIn("unavailable", report["reason"])
            self.assertEqual(json.loads((root / "report.json").read_text())["status"], "non_success")

    def test_resource_stop_retains_explicit_non_success(self):
        with tempfile.TemporaryDirectory() as directory:
            config = configuration()
            config.update(ccache=sys.executable, compiler=sys.executable, ccache_sha256=cache.digest(sys.executable), max_bytes=1)
            report = cache.run(Path(directory) / "run", config)
            self.assertEqual(report["status"], "non_success")
            self.assertIn("resource_stop", report["reason"])

    def test_existing_output_is_not_reused_or_removed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "run"
            root.mkdir()
            old = root / "report.json"
            old.write_text('{"status":"pass","unrelated":true}')
            with self.assertRaises(FileExistsError):
                cache.run(root, configuration())
            self.assertEqual(json.loads(old.read_text()), {"status": "pass", "unrelated": True})

    def test_missing_publication_capability_is_not_success(self):
        with tempfile.TemporaryDirectory() as directory:
            session = cache.Session(Path(directory), configuration())
            counters = {"direct_cache_hit": 0, "preprocessed_cache_hit": 0, "cache_miss": 0}
            with patch.object(session, "stats", return_value=counters):
                with patch.object(session, "execute", return_value={"status": "success", "exit_code": 0}):
                    with self.assertRaisesRegex(cache.Stop, "missing_capability"):
                        session.fault("absent-rename", Path("/absent/clang"), 1, "hold")

    def test_old_object_cannot_replace_failed_compilation(self):
        with tempfile.TemporaryDirectory() as directory:
            session = cache.Session(Path(directory), configuration())
            old = session.root / "work" / "old.o"
            old.write_bytes(b"old product")
            with self.assertRaisesRegex(cache.Stop, "already exists"):
                session.product("old", Path("/absent/clang"), 1)
            with patch.object(session, "execute", return_value={"status": "failure", "exit_code": 1}):
                product = session.product("failed", Path("/absent/clang"), 1)
                self.assertEqual(product["status"], "non_success")
                self.assertNotIn("object_sha256", product)

    def test_owned_cancellation_preserves_unrelated_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            session = cache.Session(root, configuration())
            unrelated = root / "unrelated-cache" / "entry"
            unrelated.write_bytes(b"unrelated cache entry")
            before = cache.digest(unrelated)
            receipt = root / "faults" / "cancel.receipt"
            source = root / "cache" / "temporary"
            target = root / "cache" / "entryR"
            source.write_bytes(b"partial native publication fixture")
            code = ("import os,time,pathlib; "
                    f"pathlib.Path({str(receipt)!r}).write_text(str(os.getpid())+'\\n'+{str(source)!r}+'\\n'+{str(target)!r}+'\\nhold\\n'); "
                    "time.sleep(60)")
            fault = {"receipt": receipt, "mode": "hold", "cancel": True}
            process = session.execute("cancel-owned", [sys.executable, "-c", code], fault=fault)
            self.assertEqual(process["status"], "cancelled")
            self.assertEqual(process["exit_code"], -signal.SIGKILL)
            self.assertEqual(cache.digest(unrelated), before)
            self.assertIsNone(session.active)

    def test_external_cancel_signal_stops_owned_work(self):
        with tempfile.TemporaryDirectory() as directory:
            session = cache.Session(Path(directory), configuration())
            with patch.object(session, "limits", side_effect=[None, KeyboardInterrupt()]):
                with self.assertRaises(cache.Stop):
                    session.execute("cancel-signal", [sys.executable, "-c", "import time; time.sleep(60)"])
            record = session.records[-1]
            self.assertEqual(record["status"], "cancelled")
            self.assertEqual(record["exit_code"], -signal.SIGKILL)

    @unittest.skipUnless(os.environ.get("CACHE_RECOVERY_CCACHE") and os.environ.get("CACHE_RECOVERY_COMPILER"),
                         "Native ccache tools need explicit paths")
    def test_native_revision_fault_and_recovery_schedule(self):
        with tempfile.TemporaryDirectory() as directory:
            config = configuration()
            config.update(ccache=os.environ["CACHE_RECOVERY_CCACHE"], compiler=os.environ["CACHE_RECOVERY_COMPILER"],
                          timeout_seconds=60, max_bytes=256 * 1024 * 1024)
            config["ccache_sha256"] = cache.digest(config["ccache"])
            root = Path(directory) / "native"
            report = cache.run(root, config)
            self.assertEqual(report["status"], "pass", report.get("reason"))
            cache.validate(root)


if __name__ == "__main__":
    unittest.main()

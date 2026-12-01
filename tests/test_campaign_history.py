"""Check the local history index with fixed campaign and measurement fixtures."""

from contextlib import closing
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import unittest


NIX = Path(__file__).resolve().parents[1] / "nix"
sys.path.insert(0, str(NIX))
from campaign_history import CHECKPOINT, FINAL, JOURNAL, HistoryError, ingest, query


MAX_WORD = (1 << 64) - 1
WORDS = [1 << 53, (1 << 53) + 1, MAX_WORD]
PRIVATE = "private-evidence-marker <>&"


def encode(value):
    return json.dumps(value).encode("utf-8")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def case(index, *outcomes):
    unresolved = {"unavailable", "unverified"}
    failure = next((outcome for outcome in outcomes if outcome not in unresolved | {"pass"}), None)
    outcome = failure or next((outcome for outcome in outcomes if outcome in unresolved), "pass")
    return {"schema": 1, "seed": (MAX_WORD + index) & MAX_WORD, "expected": WORDS,
            "outcome": outcome, "passed": outcome == "pass", "detail": PRIVATE,
            "observations": [{"backend": f"backend-{ordinal}", "phase": "execute", "outcome": item,
                              "values": WORDS if item == "pass" else None, "note": PRIVATE,
                              "location": {"uri": "file:///private/secret", "start_line": 1},
                              "process": {"stdout": PRIVATE, "stderr": PRIVATE}}
                             for ordinal, item in enumerate(outcomes)]}


def final():
    return {"schema": 1, "seed": MAX_WORD, "size": 24, "config": {"schema": 1, "lane": "clif"},
            "cranelift_version": "not-a-build-identity", "lab_version": PRIVATE,
            "requested_cases": 4, "completed_cases": 4, "passed_cases": 1, "failed_cases": 1,
            "unverified_cases": 2, "outcome": "mismatch", "detail": PRIVATE,
            "failure_groups": {"deadbeef": ["../../" + PRIVATE]},
            "results": [case(0, "pass"), case(1, "unavailable", "mismatch", "compiler_failure"),
                        case(2, "unavailable"), case(3, "unverified")]}


def checkpoint(cases, requested):
    passed = sum(item["outcome"] == "pass" for item in cases)
    unknown = sum(item["outcome"] in ("unavailable", "unverified") for item in cases)
    return {"schema": 1, "status": "partial", "requested_cases": requested,
            "completed_cases": len(cases), "passed_cases": passed,
            "failed_cases": len(cases) - passed - unknown, "unverified_cases": unknown}


class CampaignHistoryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.db = self.root / "history ?#.sqlite"

    def report(self, directory, value=None):
        path = self.root / directory / FINAL
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(encode(final() if value is None else value))
        return path

    def snapshot(self, directory, cases, *, requested=4, tail=b"", fields=None):
        path = self.root / directory / CHECKPOINT
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(encode({**checkpoint(cases, requested), **(fields or {})}))
        path.with_name(JOURNAL).write_bytes(b"".join(encode(item) + b"\n" for item in cases) + tail)
        return path

    def receipt(self, source, **fields):
        path = source.with_name("measurements.json")
        path.write_bytes(encode({"schema": 1, "campaign_sha256": digest(source.read_bytes()), **fields}))
        return path

    def rows(self, sql, parameters=()):
        with closing(sqlite3.connect(self.db)) as db:
            return db.execute(sql, parameters).fetchall()

    def test_exact_final_digest_is_idempotent_and_rebuilds(self):
        original = self.report("first")
        before = original.read_bytes()
        result = ingest(self.db, original, run_key="run-a")
        self.assertEqual(result["action"], "inserted")
        self.assertEqual(result["source_sha256"], digest(before))
        self.assertEqual(stat.S_IMODE(self.db.stat().st_mode), 0o600)
        first = query(self.db, local_paths=True)
        relocated = self.report("second")
        shutil.copyfile(original, relocated)
        self.assertEqual(ingest(self.db, relocated, run_key="run-a")["action"], "unchanged")
        self.assertEqual(query(self.db, local_paths=True), first)
        self.assertEqual(first["runs"][0]["provenance"]["report"],
                         {"path": str(original), "sha256": digest(before)})
        self.assertEqual(self.rows("SELECT COUNT(*) FROM runs"), [(1,)])
        self.assertEqual(self.rows("SELECT COUNT(*) FROM cases"), [(4,)])
        self.assertEqual(self.rows("SELECT COUNT(*) FROM observations"), [(6,)])
        with self.assertRaisesRegex(HistoryError, "different run key"):
            ingest(self.db, relocated, run_key="wrong-key")
        relocated.write_bytes(before + b"\n")
        with self.assertRaisesRegex(HistoryError, "Conflicting final report"):
            ingest(self.db, relocated, run_key="run-a")
        self.assertEqual(query(self.db, local_paths=True), first)
        self.assertEqual(original.read_bytes(), before)
        rebuild = self.root / "rebuild.sqlite"
        ingest(rebuild, original, run_key="run-a")
        self.assertEqual(query(rebuild, local_paths=True), first)

    def test_unsupported_schema_and_stale_report_count(self):
        path = self.report("first")
        ingest(self.db, path, run_key="run-a")
        before = query(self.db)
        for changes, reason in (({"schema": 2}, "Unsupported"),
                                ({"completed_cases": 3}, "incomplete"),
                                ({"passed_cases": 2, "unverified_cases": 1}, "conflict")):
            with self.subTest(changes=changes):
                rejected = self.report("rejected", {**final(), **changes})
                with self.assertRaisesRegex(HistoryError, reason):
                    ingest(self.db, rejected, run_key="run-b")
                self.assertEqual(query(self.db), before)
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("PRAGMA user_version = 2")
        with self.assertRaisesRegex(HistoryError, "Unsupported campaign history database schema"):
            ingest(self.db, path, run_key="run-a")
        with self.assertRaisesRegex(HistoryError, "Unsupported campaign history database schema"):
            query(self.db)
        self.assertEqual(self.rows("SELECT COUNT(*) FROM cases"), [(4,)])

    def test_distinct_rates_original_unknown_codes_and_lossless_words(self):
        path = self.report("first")
        ingest(self.db, path, run_key="run-a")
        report = query(self.db, lane="clif")
        self.assertEqual(report["rates"], {"passed": 1, "failed": 1, "unknown": 2, "denominator": 4,
                                           "percentages": {"passed": 25.0, "failed": 25.0, "unknown": 50.0}})
        self.assertEqual(report["unknown_reasons"], {"unavailable": 1, "unverified": 1})
        self.assertEqual(report["runs"][0]["unknown_reasons"], report["unknown_reasons"])
        self.assertEqual(self.rows("SELECT seed FROM cases ORDER BY case_index"),
                         [(str(MAX_WORD),), ("0",), ("1",), ("2",)])
        self.assertEqual(json.loads(self.rows("SELECT expected FROM cases WHERE case_index = 0")[0][0]),
                         [str(word) for word in WORDS])
        self.assertEqual(json.loads(self.rows("SELECT words FROM observations WHERE case_index = 0")[0][0]),
                         [str(word) for word in WORDS])
        self.assertEqual(self.rows("SELECT outcome FROM observations WHERE case_index = 1 ORDER BY ordinal"),
                         [("unavailable",), ("mismatch",), ("compiler_failure",)])
        for filters in ({"compiler_version": "not-a-build-identity"}, {"lane": "other"},
                        {"lane": "' OR 1=1 --"}, {"since": "2026-01-01"}):
            empty = query(self.db, **filters)
            self.assertEqual(empty["runs"], [])
            self.assertEqual(empty["rates"]["denominator"], 0)
            self.assertEqual(empty["rates"]["percentages"], dict.fromkeys(("passed", "failed", "unknown")))
        self.assertNotIn(PRIVATE.encode(), self.db.read_bytes())
        self.assertNotIn(b"file:///private/secret", self.db.read_bytes())
        self.assertNotIn(str(path).encode(), encode(report))

    def test_partial_prefix_advances_and_final_replaces_it(self):
        value = final()
        cases = value["results"]
        progress = self.snapshot("partial", cases[:2], tail=encode(cases[2]) + b"\n\xffuncommitted")
        prefix = b"".join(encode(item) + b"\n" for item in cases[:2])
        self.assertEqual(ingest(self.db, progress, run_key="run-a", partial=True)["action"], "inserted")
        self.assertEqual(query(self.db)["rates"]["denominator"], 0)
        report = query(self.db, state="partial", local_paths=True)
        run = report["runs"][0]
        self.assertEqual((run["requested"], run["completed"], run["verdict"]), (4, 2, None))
        self.assertEqual(run["null_reasons"]["verdict"], "partial_run")
        self.assertEqual(run["provenance"]["journal_prefix"],
                         {"sha256": digest(prefix), "path": str(progress.with_name(JOURNAL))})
        self.assertEqual(query(self.db, state="all")["rates"]["denominator"], 2)
        self.assertEqual(ingest(self.db, progress, run_key="run-a", partial=True)["action"], "unchanged")
        progress = self.snapshot("partial", cases[:3], tail=b"\xffincomplete")
        self.assertEqual(ingest(self.db, progress, run_key="run-a", partial=True)["action"], "advanced")
        self.assertEqual(query(self.db, state="partial")["runs"][0]["completed"], 3)
        stale = self.snapshot("stale", cases[:2])
        with self.assertRaisesRegex(HistoryError, "Stale checkpoint"):
            ingest(self.db, stale, run_key="run-a", partial=True)
        path = self.report("complete", value)
        self.assertEqual(ingest(self.db, path, run_key="run-a")["action"], "finalized")
        self.assertEqual(query(self.db, state="partial")["runs"], [])
        self.assertEqual(query(self.db, state="all")["rates"]["denominator"], 4)
        self.assertEqual(self.rows("SELECT COUNT(*) FROM observations"), [(6,)])
        self.assertEqual(ingest(self.db, progress, run_key="run-a", partial=True)["state"], "final")

    def test_empty_checkpoint_and_full_checkpoint_have_no_verdict(self):
        value = final()
        progress = self.snapshot("partial", [], tail=b"\xffignore this tail")
        ingest(self.db, progress, run_key="run-a", partial=True)
        run = query(self.db, state="partial")["runs"][0]
        self.assertIsNone(run["seed"])
        self.assertIsNone(run["verdict"])
        self.assertEqual(run["rates"]["denominator"], 0)
        self.assertEqual(run["provenance"]["journal_prefix"]["sha256"], digest(b""))
        self.snapshot("partial", value["results"])
        ingest(self.db, progress, run_key="run-a", partial=True)
        run = query(self.db, state="partial")["runs"][0]
        self.assertEqual(run["completed"], 4)
        self.assertIsNone(run["verdict"])
        self.assertEqual(query(self.db)["runs"], [])

    def test_partial_rejects_short_journal_stale_counts_and_conflicting_prefix(self):
        value = final()
        cases = value["results"]
        progress = self.snapshot("partial", cases[:2])
        ingest(self.db, progress, run_key="run-a", partial=True)
        before = query(self.db, state="all")
        short = self.snapshot("short", cases[:2])
        journal = short.with_name(JOURNAL)
        journal.write_bytes(journal.read_bytes()[:-1])
        with self.assertRaisesRegex(HistoryError, "Journal is short"):
            ingest(self.db, short, run_key="run-a", partial=True)
        bad = self.snapshot("stale-counts", cases[:2], fields={"passed_cases": 2, "failed_cases": 0})
        with self.assertRaisesRegex(HistoryError, "conflict"):
            ingest(self.db, bad, run_key="run-a", partial=True)
        wrong_size = self.snapshot("wrong-total", cases[:2], requested=5)
        with self.assertRaisesRegex(HistoryError, "Conflicting requested_cases"):
            ingest(self.db, wrong_size, run_key="run-a", partial=True)
        changed = deepcopy(value)
        changed["results"][0]["observations"][0]["note"] = "changed evidence"
        divergent = self.snapshot("divergent", changed["results"][:3])
        with self.assertRaisesRegex(HistoryError, "Conflicting committed case prefix"):
            ingest(self.db, divergent, run_key="run-a", partial=True)
        divergent_final = self.report("divergent-final", changed)
        with self.assertRaisesRegex(HistoryError, "Conflicting committed case prefix"):
            ingest(self.db, divergent_final, run_key="run-a")
        self.assertEqual(query(self.db, state="all"), before)

    def test_prefix_fingerprint_preserves_decimal_tokens(self):
        value = final()
        value["results"][0]["extension"] = "number-marker"
        progress = self.snapshot("partial", value["results"][:1])
        journal = progress.with_name(JOURNAL)
        journal.write_bytes(journal.read_bytes().replace(b'"number-marker"', b"1.00000000000000001"))
        ingest(self.db, progress, run_key="run-a", partial=True)
        path = self.report("complete", value)
        raw = path.read_bytes()
        path.write_bytes(raw.replace(b'"number-marker"', b"1.00000000000000002"))
        with self.assertRaisesRegex(HistoryError, "Conflicting committed case prefix"):
            ingest(self.db, path, run_key="run-a")
        path.write_bytes(raw.replace(b'"number-marker"', b"1.00000000000000001"))
        self.assertEqual(ingest(self.db, path, run_key="run-a")["action"], "finalized")

    def test_transaction_rolls_back_failure_during_final_replacement(self):
        value = final()
        progress = self.snapshot("partial", value["results"][:1])
        ingest(self.db, progress, run_key="run-a", partial=True)
        before = query(self.db, state="all", local_paths=True)
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("""CREATE TRIGGER reject_fixture BEFORE INSERT ON observations
                          WHEN NEW.case_index = 2 BEGIN SELECT RAISE(ABORT, 'fixture failure'); END""")
        path = self.report("complete", value)
        with self.assertRaisesRegex(sqlite3.IntegrityError, "fixture failure"):
            ingest(self.db, path, run_key="run-a")
        self.assertEqual(query(self.db, state="all", local_paths=True), before)
        self.assertEqual(self.rows("SELECT COUNT(*) FROM cases"), [(1,)])
        self.assertEqual(self.rows("SELECT COUNT(*) FROM observations"), [(1,)])

    def test_series_group_by_coverage_build_and_duration_scope(self):
        common = {"compiler": {"tool": "cranelift", "version": "1", "build": "exe-a"},
                  "target": "target-a", "workload": "fixed-workload"}
        coverage = {"metric": "regions", "unit": "regions", "scope": "compiler",
                    "instrumentation": "llvm-cov-1", "source_map": "map-a", "numerator": 2, "denominator": 10}
        duration = {"unit": "ms", "scope": "campaign", "host": "host-a", "profile": "release", "value": 0}
        specimens = [
            {**common, "run_date": "2026-01-01", "coverage": [coverage], "duration": duration},
            {**common, "run_date": "2026-01-02T02:00:00+02:00",
             "coverage": [{**coverage, "numerator": 3}], "duration": {**duration, "value": 1.25}},
            {**common, "run_date": "2026-01-03", "coverage": [coverage],
             "duration": {**duration, "scope": "compile", "value": 5}},
            {**common, "run_date": "2026-01-04", "coverage": [{**coverage, "source_map": "map-b"}],
             "duration": None},
            {**common, "run_date": "2026-01-05", "compiler": {**common["compiler"], "build": "exe-b"},
             "coverage": [coverage], "duration": duration},
            {**common, "run_date": "2026-01-06", "compiler": None,
             "coverage": [coverage], "duration": duration},
            {**common, "coverage": [coverage], "duration": duration},
        ]
        for index, specimen in enumerate(specimens, start=1):
            key = f"run-{index}"
            path = self.report(key, {**final(), "lab_version": key})
            receipt = self.receipt(path, **specimen)
            ingest(self.db, path, run_key=key, measurements=receipt)
        result = query(self.db)
        coverage_series = {(s["identity"]["compiler"]["build"], s["identity"]["source_map"]): s["points"]
                           for s in result["series"]["coverage"]}
        self.assertEqual({key: [p["run_key"] for p in points] for key, points in coverage_series.items()},
                         {("exe-a", "map-a"): ["run-1", "run-2", "run-3"],
                          ("exe-a", "map-b"): ["run-4"], ("exe-b", "map-a"): ["run-5"]})
        point = coverage_series[("exe-a", "map-a")][1]
        self.assertEqual((point["run_date"], point["numerator"], point["denominator"], point["unit"]),
                         ("2026-01-02T00:00:00.000000Z", 3, 10, "regions"))
        expected_receipt = self.root / "run-2" / "measurements.json"
        self.assertEqual(point["provenance"], {"sha256": digest(expected_receipt.read_bytes())})
        times = {(s["identity"]["compiler"]["build"], s["identity"]["scope"]): s["points"]
                 for s in result["series"]["duration"]}
        self.assertEqual({key: [(p["run_key"], p["value"], p["unit"]) for p in points]
                          for key, points in times.items()},
                         {("exe-a", "campaign"): [("run-1", 0, "ms"), ("run-2", 1.25, "ms")],
                          ("exe-a", "compile"): [("run-3", 5, "ms")],
                          ("exe-b", "campaign"): [("run-5", 0, "ms")]})
        self.assertIsNone(result["runs"][3]["duration"])
        self.assertEqual(result["runs"][3]["null_reasons"]["duration"], "not_recorded")
        self.assertEqual(result["runs"][5]["series_exclusion_reasons"], ["missing_compiler"])
        self.assertEqual(result["runs"][6]["series_exclusion_reasons"], ["missing_run_date"])
        selected = query(self.db, since="2026-01-02", until="2026-01-05", lane="clif",
                         compiler_tool="cranelift", compiler_version="1", compiler_build="exe-a")
        self.assertEqual([run["run_key"] for run in selected["runs"]], ["run-2", "run-3", "run-4"])
        self.assertEqual(selected["rates"]["denominator"], 12)
        self.assertEqual(len(query(self.db, compiler_version="1", compiler_build="exe-b")["runs"]), 1)

    def test_measurement_receipt_binding_and_conflicts(self):
        source = self.report("first")
        receipt = self.receipt(source, campaign_sha256="wrong")
        with self.assertRaisesRegex(HistoryError, "campaign_sha256"):
            ingest(self.db, source, run_key="run-a", measurements=receipt)
        self.assertFalse(self.db.exists())
        self.receipt(source, run_date="2026-01-01")
        ingest(self.db, source, run_key="run-a", measurements=receipt)
        before = query(self.db)
        self.assertEqual(ingest(self.db, source, run_key="run-a", measurements=receipt)["action"], "unchanged")
        self.receipt(source, run_date="2026-01-02")
        with self.assertRaisesRegex(HistoryError, "Conflicting measurement receipt"):
            ingest(self.db, source, run_key="run-a", measurements=receipt)
        self.assertEqual(query(self.db), before)

    def test_read_only_cli_and_source_safety(self):
        script = NIX / "campaign-history.py"

        def cli(*args):
            return subprocess.run([sys.executable, str(script), *map(str, args)],
                                  capture_output=True, text=True, check=False)

        self.assertNotEqual(cli("query", "--db", self.db).returncode, 0)
        self.assertFalse(self.db.exists())
        source = self.report("first")
        self.assertNotEqual(cli("ingest", "--db", self.db, source).returncode, 0)
        overlap = source.parent / "hardlink.sqlite"
        overlap.hardlink_to(source)
        with self.assertRaisesRegex(HistoryError, "overlap source evidence"):
            ingest(overlap, source, run_key="run-a")
        symlink = source.parent / "link" / FINAL
        symlink.parent.mkdir()
        symlink.symlink_to(source)
        with self.assertRaises(OSError):
            ingest(self.db, symlink, run_key="run-a")
        result = cli("ingest", "--db", self.db, "--run-key", "run-a", source)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["source_sha256"], digest(source.read_bytes()))
        before = self.db.read_bytes()
        result = cli("query", "--db", self.db, "--local-paths")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), query(self.db, local_paths=True))
        self.assertEqual(self.db.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()

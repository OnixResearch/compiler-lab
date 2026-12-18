"""Controls for the HotSpot runtime log and the unsigned result stream."""

from pathlib import Path
import tempfile
import unittest

from validation.hotspot_method.evidence import compare_words, compilation


class CompilationLogTests(unittest.TestCase):
    # r[verify hotspot_method.installation]
    entry = '<nmethod compile_id="7" compiler="c2" method="Case generated (JJ)J" entry="0x100"/>'
    plan = '<compilation_log><task><uncommon_trap compile_id="7"/></task></compilation_log>'

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.log = Path(work.name) / "log.xml"

    def document(self, events):
        return f'<hotspot_log process="12"><tty>{events}<tty_done/></tty>{self.plan}<hotspot_log_done/></hotspot_log>'

    def check(self, text):
        self.log.write_text(text)
        return compilation(self.log, 12)

    def test_only_later_runtime_events_for_the_installed_entry(self):
        trap = '<uncommon_trap compile_id="7" reason="unloaded" action="reinterpret"/>'
        invalidation = '<make_not_entrant compile_id="7" compiler="c2"/>'
        events = trap + self.entry + trap.replace('"7"', '"6"') + trap + invalidation
        result = self.check(self.document(events))
        self.assertEqual(result["status"], "installed")
        entry, = result["installations"]
        self.assertEqual(entry["compile_id"], "7")
        self.assertEqual([e["kind"] for e in entry["events"]], ["uncommon_trap", "make_not_entrant"])
        self.assertEqual(entry["events"][0]["reason"], "unloaded")

    def test_no_normal_c2_entry_for_the_exact_method(self):
        for old, new in (("nmethod", "task_queued"), ("Case generated", "Other generated"),
                         ("(JJ)J", "(JI)J"), ('"c2"', '"c1"'), ("entry=", 'compile_kind="osr" entry='),
                         ("entry=", 'osr_bci="17" entry=')):
            with self.subTest(change=new):
                result = self.check(self.document(self.entry.replace(old, new)))
                self.assertEqual(result["status"], "not-recorded")
                self.assertEqual(result["installations"], [])

    def test_missing_unfinished_or_wrong_process_log_is_not_tier_evidence(self):
        self.assertEqual(compilation(self.log, 12)["status"], "unavailable")
        text = self.document(self.entry)
        for invalid in (text[:-10], text.replace("<hotspot_log_done/>", ""), text.replace("<tty_done/>", ""),
                        text.replace('process="12"', 'process="13"'), self.document(self.entry * 2)):
            with self.subTest(text=invalid):
                self.assertEqual(self.check(invalid)["status"], "unverified")


class ResultStreamTests(unittest.TestCase):
    # r[verify hotspot_method.shared_class]
    def test_order_length_and_decimal_syntax_are_part_of_the_result(self):
        expected = [0, 18446744073709551615]
        good = b"0\n18446744073709551615\n"
        self.assertEqual(compare_words(good, expected)["matched_words"], 2)
        for output, row, reason in ((b"0\n0\n", 1, "wrong-word"), (b"0\n", 1, "missing-word"),
                                    (good + b"1\n", 2, "extra-word"), (b"CompileCommand: quiet\n" + good, 0, "invalid-word"),
                                    (good + b"\n", 2, "invalid-word"), (b"0\n18446744073709551616\n", 1, "invalid-word")):
            with self.subTest(output=output):
                result = compare_words(output, expected)
                self.assertEqual(result["status"], "mismatch")
                self.assertEqual(result["first_difference"]["row"], row)
                self.assertEqual(result["first_difference"]["reason"], reason)

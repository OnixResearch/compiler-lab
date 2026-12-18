"""Check loop attribution in Clang YAML optimization records."""

import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from validation.native_vector_batches.remarks import classify_loop

try:
    import yaml
except ImportError:
    yaml = None


PASSED = """--- !Passed
Pass: loop-vectorize
Name: Vectorized
DebugLoc: { File: batch.c, Line: 4, Column: 5 }
Function: batch
Args:
  - String: 'vectorized loop (vectorization width: '
  - VectorizationFactor: '2'
  - String: ', interleaved count: '
  - InterleaveCount: '4'
  - String: ')'
...
"""
MISSED = """--- !Missed
Pass: loop-vectorize
Name: MissedDetails
DebugLoc: { File: batch.c, Line: 4, Column: 5 }
Function: batch
Args:
  - String: '!Passed loop-vectorize Vectorized VectorizationFactor: 2 InterleaveCount: 4'
...
"""
CWD = Path('/build/vector-case')


def classify(text):
    return classify_loop(text, CWD / 'batch.c', CWD, 'batch', 4, 5)


class OptionalParserTests(unittest.TestCase):
    def test_missing_parser_is_not_scalar_absence(self):
        with patch.dict(sys.modules, {'yaml': None}):
            self.assertEqual(classify(''), {'status': 'unavailable'})


@unittest.skipIf(yaml is None, 'loop remark tests require optional PyYAML 6')
class LoopRemarkTests(unittest.TestCase):
    def test_exact_match(self):
        for file in ('batch.c', './batch.c', str(CWD / 'batch.c')):
            with self.subTest(file=file):
                stream = PASSED.replace('Line: 4', 'Line: 7') + PASSED.replace('batch.c', file) + MISSED
                self.assertEqual(classify(stream), {'status': 'vectorized', 'width': 2, 'interleave': 4})

    def test_other_records_do_not_establish_coverage(self):
        for old, new in [('Line: 4', 'Line: 6'), ('Column: 5', 'Column: 6'),
                         ('batch.c', 'other/batch.c'), ('Function: batch', 'Function: batch.1'),
                         ('!Passed', '!Analysis'), ('loop-vectorize', 'slp-vectorizer'),
                         ('Name: Vectorized', 'Name: Other')]:
            with self.subTest(field=old):
                self.assertEqual(classify(PASSED.replace(old, new)), {'status': 'not-recorded'})

    def test_valid_scalar_stream(self):
        for text in ('', MISSED):
            with self.subTest(text=text):
                self.assertEqual(classify(text), {'status': 'not-recorded'})

    def test_incomplete_or_ambiguous_positive(self):
        for old, new in [('Function: batch\n', ''), ('Pass: loop-vectorize\n', ''),
                         ('DebugLoc: { File: batch.c, Line: 4, Column: 5 }\n', ''),
                         (', Column: 5', ''), ('Line: 4', 'Line: true'),
                         ('Column: 5', 'Column: 7, Column: 5'),
                         ('Function: batch', 'Function: other\nFunction: batch'),
                         ("  - InterleaveCount: '4'\n", ''),
                         ("InterleaveCount: '4'", "InterleaveCount: '4'\n  - InterleaveCount: '4'"),
                         ('VectorizationFactor:', 'String:'), ("'2'", "'1'"),
                         ("'2'", "'2 lanes'"), ("'4'", '-1'), ("'4'", '0')]:
            with self.subTest(old=old, new=new):
                self.assertEqual(classify(PASSED.replace(old, new)), {'status': 'unverified'})
        self.assertEqual(classify(PASSED + PASSED), {'status': 'unverified'})

    def test_invalid_document_invalidates_entire_stream(self):
        for invalid in ('--- [', '--- !Passed []', '--- plain text', '---\n',
                        '--- !!python/object:object {}', MISSED.replace('Args:', 'Args: {}\nBad:')):
            for prefix in (PASSED, MISSED):
                with self.subTest(invalid=invalid, prefix=prefix):
                    self.assertEqual(classify(prefix + invalid), {'status': 'unverified'})

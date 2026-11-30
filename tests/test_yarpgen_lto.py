"""Check retained inputs, refusal paths, and optional native replay."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from validation.yarpgen_lto import run


class YarpgenLtoTests(unittest.TestCase):
    def test_frozen_corpus(self):
        cases = run.load_corpus(run.CORPUS)
        self.assertEqual([case['name'] for case, _ in cases],
                         [f'seed-{seed:04d}' for seed in range(1, 9)])
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / 'corpus'
            shutil.copytree(run.CORPUS, root)
            header = root / 'seed-0008' / 'init.h'
            header.write_bytes(header.read_bytes() + b'\n')
            with self.assertRaisesRegex(ValueError, 'seed-0008/init.h'):
                run.load_corpus(root)
            receipt = root / 'receipt.json'
            receipt.write_bytes(receipt.read_bytes() + b'\n')
            with self.assertRaisesRegex(ValueError, 'receipt digest mismatch'):
                run.load_corpus(root)

    def test_order_substitution_and_format_guard(self):
        for mode, magic in [('ordinary', b'\x7fELF'), ('thin', run.BITCODE[0])]:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                paths = [Path(temp) / name for name in run.OBJECTS]
                paths[0].write_bytes(magic + b'a')
                paths[1].write_bytes(magic + b'b')
                recorded = [run.object_record(path) for path in paths]
                target = 'x86_64-unknown-linux-gnu'
                self.assertIsNone(run.check_objects(paths, recorded, mode, target))
                self.assertEqual(run.check_objects(paths[::-1], recorded, mode, target),
                                 'ordered object identity mismatch')
                paths[0].write_bytes(paths[1].read_bytes())
                self.assertEqual(run.check_objects(paths, recorded, mode, target),
                                 'ordered object identity mismatch')
                paths[0].write_bytes(b'invalid')
                recorded[0] = run.object_record(paths[0])
                self.assertEqual(run.check_objects(paths, recorded, mode, target),
                                 'unexpected object format')

    def test_output_check(self):
        for stdout, status in [('5\n', 'agreement'), ('4\n', 'discrepancy'),
                               ('5\n\n', 'malformed-output'), ('５\n', 'malformed-output'),
                               ('18446744073709551616\n', 'malformed-output')]:
            with self.subTest(stdout=stdout):
                self.assertEqual(run.check_output({'exit': 0, 'stdout': stdout, 'stderr': ''}, 5)[0],
                                 status)
        self.assertEqual(run.check_output({'exit': -9, 'stdout': '5\n', 'stderr': ''}, 5)[0],
                         'execution-failure')

    def test_missing_linker_refuses_without_compilation(self):
        if (run.platform.system(), run.platform.machine()) not in run.TARGETS:
            self.skipTest('unsupported native target')
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            args = ['--clangxx', sys.executable, '--linker', root / 'missing-ld',
                    '--out', root / 'out']
            if run.platform.system() == 'Darwin':
                (root / 'SDKSettings.json').write_text('{}')
                args.extend(['--sdk', root])
            result = subprocess.run([sys.executable, run.__file__, *args], capture_output=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            report = json.loads((root / 'out' / 'report.json').read_text())
            self.assertEqual(report['outcome'], 'refused')
            self.assertIn('missing-ld', report['error'])
            self.assertEqual(report['cases'], [])
            self.assertEqual(list((root / 'out').iterdir()), [root / 'out' / 'report.json'])

    @unittest.skipUnless(os.getenv('YARPGEN_CLANGXX') and os.getenv('YARPGEN_LINKER'),
                         'set YARPGEN_CLANGXX and YARPGEN_LINKER for native verification')
    def test_native_smoke_and_source_only_replay(self):
        command = [sys.executable, run.__file__, '--clangxx', os.environ['YARPGEN_CLANGXX'],
                   '--linker', os.environ['YARPGEN_LINKER']]
        if run.platform.system() == 'Darwin':
            command.extend(['--sdk', os.environ['YARPGEN_SDK']])
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            prior = root / 'prior.json'
            for step in ('smoke', 'replay'):
                out = root / step
                extra = ['--replay', prior] if step == 'replay' else []
                result = subprocess.run([*command, '--out', out, *extra], capture_output=True)
                report = json.loads((out / 'report.json').read_text())
                self.assertEqual(result.returncode, 0, json.dumps(report, indent=2))
                self.assertEqual(len(report['cases']), 8)
                for case in report['cases']:
                    self.assertEqual([cell['mode'] for cell in case['modes']], list(run.MODES))
                    for cell in case['modes']:
                        self.assertEqual(cell['outcome'], 'agreement')
                        self.assertTrue(cell['swapped_objects_control']['pass'])
                        self.assertEqual(cell['wrong_checksum_control']['outcome'], 'discrepancy')
                        self.assertEqual(Path(cell['binary']['path']).parent,
                                         (out / case['name'] / cell['mode']).resolve())
                if step == 'smoke':
                    shutil.move(out / 'report.json', prior)
                    shutil.rmtree(out)


if __name__ == '__main__':
    unittest.main()

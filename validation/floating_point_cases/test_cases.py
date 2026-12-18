import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from . import build, cases, run

VECTORS = json.loads((build.LANE / 'vectors.json').read_bytes())
BUILD = os.getenv('FP_CASES_BUILD')


class Cases(unittest.TestCase):
    def test_frozen_seed_and_bounds(self):
        for bits in (32, 64):
            for policy in cases.PROFILES:
                with self.subTest(bits=bits, policy=policy):
                    case = cases.generate(bits, policy, VECTORS['seed'], VECTORS['size'])
                    first_random = {'add': 15, 'reinterpret': 13, 'split': 17, 'fused': 17}[policy]
                    self.assertEqual(case['rows'][first_random], VECTORS['first_random'][f'{bits}:{policy}'])
                    self.assertEqual(len(cases.generate(bits, policy, 2**64 - 1, 128)['rows']), 128)
                    self.assertEqual(run.read_case(cases.encode(case)), case)
        for size in (-1, 0, 129):
            with self.assertRaises(ValueError):
                cases.generate(32, 'add', 0, size)
        case = cases.generate(64, 'add', 7, 1)
        for bad in (dict(policy='fast'), dict(width=32), dict(rows=[['0' * 8] * 2]),
                    dict(rows=[['0' * 16]]), dict(rows=[['A' * 16] * 2])):
            with self.assertRaises(ValueError):
                cases.validate(dict(case, **bad))

    def test_clean_process_generation(self):
        with tempfile.TemporaryDirectory() as directory:
            p, q = (Path(directory) / name for name in ('one', 'two'))
            for out in (p, q):
                subprocess.run([sys.executable, '-m', run.__spec__.name, 'generate', '--width', '32',
                                '--policy', 'add', '--seed', '7', '--size', '18', '--out', str(out)],
                               check=True, timeout=10)
            self.assertEqual(p.read_bytes(), q.read_bytes())

    def test_nan_membership(self):
        for bits in (32, 64):
            case = cases.generate(bits, 'add', 7, 1)
            exp, q, _ = cases.masks(bits)
            sign = 1 << (bits - 1)
            canonical = exp | q
            for operands, kind in (([exp, sign | exp], 'canonical-nan'),
                                   ([sign | canonical, 0], 'canonical-nan'),
                                   ([sign | exp | 1, 0], 'arithmetic-nan'),
                                   ([canonical | 3, 0], 'arithmetic-nan')):
                p = cases.predicate(case, 'wasmi', operands, canonical)
                self.assertEqual(p['id'], kind)
                for actual in (canonical, sign | canonical):
                    self.assertEqual(cases.classify(p, canonical, actual, bits), 'match')
                expect = 'match' if kind == 'arithmetic-nan' else 'outside-nan-set'
                self.assertEqual(cases.classify(p, canonical, sign | canonical | 5, bits), expect)
                for invalid in (exp, exp | 1):
                    self.assertEqual(cases.classify(p, canonical, invalid, bits), 'outside-nan-set')
            signaling = sign | exp | 1
            p = cases.predicate(dict(case, policy='reinterpret'), 'wasmi', [signaling], signaling)
            self.assertEqual(cases.classify(p, signaling, signaling | q, bits), 'wrong-bits')
            with self.assertRaises(ValueError):
                cases.predicate(case, 'unknown', [0, 0], 0)
            with self.assertRaisesRegex(ValueError, 'unsupported'):
                run.check_contract(cases.generate(bits, 'fused', 7, 1), 'wasmi', 'none')


@unittest.skipUnless(BUILD, 'set FP_CASES_BUILD to an opt-in native and SoftFloat build')
class Integration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.build = Path(BUILD).resolve()

    def run_case(self, bits, policy, backend, control='none', name='run', size=18):
        case = cases.generate(bits, policy, 7, size)
        bundle = self.root / name
        result = run.fresh(cases.encode(case), bundle, self.build, backend, run.TOOLS, control)
        self.assertEqual(result['counts']['errors'], 0, result['rows'])
        if control == 'none':
            self.assertEqual(result['counts']['mismatched'], 0, result['rows'])
        return bundle, result

    def test_all_strict_paths(self):
        for bits in (32, 64):
            for policy in cases.PROFILES:
                engines = ('native',) if policy == 'fused' else ('native', *run.ENGINES)
                for engine in engines:
                    with self.subTest(bits=bits, policy=policy, engine=engine):
                        _, result = self.run_case(bits, policy, engine, name=f'{bits}-{policy}-{engine}')
                        rows = result['rows']
                        if policy == 'add':
                            prefix = VECTORS['add_prefix'][str(bits)]
                            self.assertEqual([r['actual'] for r in rows[:len(prefix)]], prefix)
                            self.assertEqual(rows[9]['verdict'], 'excluded' if engine == 'native' else 'match')
                        elif policy == 'reinterpret':
                            self.assertTrue(all(r['actual'] == r['operands'][0] for r in rows))
                        else:
                            expected = VECTORS['fused_witness'][str(bits)] if policy == 'fused' else cases.word(0, bits)
                            self.assertEqual(rows[0]['actual'], expected)

    def test_wasm_artifact_determinism(self):
        first, _ = self.run_case(32, 'add', 'wasmi', size=1, name='first')
        second, _ = self.run_case(32, 'add', 'wasmi', size=1, name='second')
        for name in ('case.json', 'case.wat', 'case.wasm'):
            self.assertEqual((first / name).read_bytes(), (second / name).read_bytes())

    def test_labeled_controls(self):
        for bits in (32, 64):
            for control, policy, row in [('flush', 'add', 1), ('zero-sign', 'add', 0),
                                         ('swap-fusion', 'split', 0), ('swap-fusion', 'fused', 0),
                                         ('quiet-reinterpret', 'reinterpret', 0)]:
                name = f'{bits}-{policy}-{control}'
                _, result = self.run_case(bits, policy, 'native', control, name)
                self.assertNotEqual(result['rows'][row]['verdict'], 'match')
        _, result = self.run_case(64, 'add', 'native', 'narrow-f64', 'narrow')
        self.assertEqual(result['rows'][6]['verdict'], 'wrong-bits')

    def test_stale_reference_and_bundle_drift(self):
        stale = self.root / 'stale'
        shutil.copytree(self.build, stale)
        with (stale / 'oracle').open('ab') as output:
            output.write(b'changed')
        with self.assertRaisesRegex(ValueError, 'invalid reference'):
            run.fresh(cases.encode(cases.generate(32, 'add', 7, 1)), self.root / 'refused', stale,
                      'native', run.TOOLS, 'none')
        self.assertFalse((self.root / 'refused').exists())
        bundle, _ = self.run_case(32, 'add', 'wasmi')
        manifest = json.loads((bundle / 'manifest.json').read_bytes())
        manifest['settings']['tools']['wasmi']['sha256'] = 'bad'
        (bundle / 'manifest.json').write_bytes(cases.encode(manifest))
        with self.assertRaisesRegex(ValueError, 'tool drift'):
            run.load_bundle(bundle)
        with (bundle / 'case.json').open('ab') as output:
            output.write(b' ')
        with self.assertRaisesRegex(ValueError, 'stale inputs'):
            run.load_bundle(bundle)

    def test_reduction_and_process_failure(self):
        source, _ = self.run_case(32, 'add', 'wasmi', 'zero-sign', size=9)
        real_invoke = run.invoke

        def timeout_for_changed_row(tools, backend, module, call, fuel, timeout):
            if call[1] in ([0, -2147483648], [-2147483648, 0]):
                return dict(kind='timeout', exit=None, stdout='', stderr='')
            return real_invoke(tools, backend, module, call, fuel, timeout)

        reduced = self.root / 'reduced'
        identity = run.implementation()
        with patch.object(run, 'implementation', return_value=identity), patch.object(run, 'invoke', timeout_for_changed_row):
            result = run.reduce_bundle(source, reduced)
        self.assertEqual(result['counts']['generated'], 1)
        self.assertEqual(result['rows'][0]['operands'], ['80000000', '80000000'])
        self.assertEqual(result['rows'][0]['verdict'], 'lost-zero-sign')
        for name in ('original', 'final'):
            status, _ = run.replay(reduced / name, self.root / f'replay-{name}')
            self.assertEqual(status, 'reproduced')

    def test_replay_accepts_legal_nan_variation(self):
        source, saved = self.run_case(64, 'add', 'wasmi')
        real_invoke = run.invoke
        identity = run.implementation()
        target = saved['rows'][12]

        def different_nan(tools, backend, module, call, fuel, timeout):
            if call[1] == [run.signed(int(w, 16), 64) for w in target['operands']]:
                result = real_invoke(tools, backend, module, call, fuel, timeout)
                result['value'] ^= 1
                result['stdout'] = f"{run.signed(result['value'], 64)}\n"
                return result
            return real_invoke(tools, backend, module, call, fuel, timeout)

        with patch.object(run, 'implementation', return_value=identity), patch.object(run, 'invoke', different_nan):
            status, replayed = run.replay(source, self.root / 'replay')
        self.assertEqual(status, 'reproduced')
        self.assertNotEqual(target['actual'], replayed['rows'][12]['actual'])


if __name__ == '__main__':
    unittest.main()

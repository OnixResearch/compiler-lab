import copy
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
VALIDATION = ROOT / 'validation/explicit_simd'
sys.path.insert(0, str(VALIDATION))
import cases
import native
import run
import reduce

FIXTURE = VALIDATION / 'seed-23.json'
DRIVER = Path(os.environ.get('EXPLICIT_SIMD_DRIVER', run.DEFAULT_DRIVER)).resolve()
CLANG = os.environ.get('EXPLICIT_SIMD_CLANG', 'clang')
MISSING = str(VALIDATION / 'absent-tool')


class CaseTests(unittest.TestCase):
    def setUp(self):
        self.case = cases.load(FIXTURE)

    def test_frozen_codec_and_two_processes(self):
        self.assertEqual(cases.encode(cases.generate(23, 5, 2)), FIXTURE.read_bytes())
        with tempfile.TemporaryDirectory() as tmp:
            a, b = (Path(tmp) / n for n in ('a', 'b'))
            for path in (a, b):
                subprocess.run([sys.executable, str(VALIDATION / 'run.py'), 'generate', str(path),
                                '--seed', '23', '--size', '12', '--rows', '4'], check=True)
            self.assertEqual(a.read_bytes(), b.read_bytes())
            self.assertNotEqual(a.read_bytes(), cases.encode(cases.generate(24, 12, 4)))

    def test_invalid_cases_stop_before_emission(self):
        for bad in ('selector', 'forward', 'shape', 'size', 'word', 'op', 'arity', 'row_bound', 'seed', 'version'):
            case = copy.deepcopy(self.case)
            if bad == 'selector':
                case['steps'][0]['lanes'][3] = 8
            elif bad == 'forward':
                case['steps'][0]['args'][1] = 2
            elif bad == 'shape':
                case['inputs'][0][0].pop()
            elif bad == 'size':
                case['size'] = 33
            elif bad == 'word':
                case['inputs'][0][0][0] = True
            elif bad == 'op':
                case['steps'][0]['op'] = 'mul'
            elif bad == 'arity':
                case['steps'][0]['args'].append(0)
            elif bad == 'row_bound':
                case['inputs'] *= 17
            elif bad == 'seed':
                case['seed'] = -1
            else:
                case['version'] = 2
            with self.subTest(bad=bad), tempfile.TemporaryDirectory() as tmp:
                bundle = Path(tmp) / 'invalid'
                with self.assertRaises(ValueError):
                    run.capture(bundle, case, 'none', MISSING, MISSING, 10)
                self.assertFalse(bundle.exists())

    def test_invalid_selector_fixture(self):
        with self.assertRaisesRegex(ValueError, 'selector'):
            cases.load(VALIDATION / 'invalid-selector.json')

    def test_ordered_words_and_partial_output(self):
        obs = cases.evaluate(self.case)
        self.assertEqual(obs[0][0], [7, 0, 7, 4])
        self.assertEqual(obs[1][1], [0, 0xffffffff, 0xffffffff, 0xffffffff])
        self.assertEqual(obs[1][3], [0xffffffff, 0xffffffff, 0, 0])
        self.assertEqual(obs[1][4], [0xffffffff, 0xffffffff, 0xffffffff, 0xffffffff])
        self.assertEqual(obs[0][4], [4, 5, 6, 7])
        obs[0][0][0], obs[0][0][1] = obs[0][0][1], obs[0][0][0]
        self.assertEqual(cases.compare(self.case, obs), {'row': 0, 'step': 0, 'lane': 0,
                         'operation': 'shuffle', 'expected': 7, 'actual': 0})
        obs[-1][-1].pop()
        with self.assertRaisesRegex(ValueError, 'shape'):
            cases.compare(self.case, obs)
        with self.assertRaisesRegex(ValueError, 'incomplete'):
            cases.decode(self.case, b'\0' * 4)

    def test_lane_rules_with_nonuniform_words(self):
        case = cases.validate({
            'profile': 'i32x4', 'version': 1, 'seed': 0, 'size': 4,
            'inputs': [[[0xffffffff, 0x80000000, 0xf0f0f0f0, 0x7fffffff],
                        [1, 0x80000000, 0x12345678, 0xffffffff]]],
            'steps': [{'op': 'add', 'args': [0, 1]},
                      {'op': 'lt_s', 'args': [0, 1]},
                      {'op': 'bitselect', 'args': [0, 1, 0]},
                      {'op': 'shuffle', 'args': [0, 1], 'lanes': [3, 3, 5, 5]}]})
        add, less, select, shuffle = cases.evaluate(case)[0]
        self.assertEqual(add, [0, 0, 0x03254768, 0x7ffffffe])
        self.assertEqual(less, [0xffffffff, 0, 0xffffffff, 0])
        self.assertEqual(select, [0xffffffff, 0x80000000, 0xf2f4f6f8, 0xffffffff])
        self.assertEqual(shuffle, [0x7fffffff, 0x7fffffff, 0x80000000, 0x80000000])

    def test_truncated_and_excess_lane_output(self):
        width = 16 * len(self.case['steps']) * len(self.case['inputs'])
        complete = cases.decode(self.case, b'\0' * width)
        self.assertEqual(len(complete), len(self.case['inputs']))
        self.assertTrue(all(len(row) == len(self.case['steps']) for row in complete))
        for bad in (width - 16, width - 1, width + 16):
            with self.subTest(bytes=bad), self.assertRaisesRegex(ValueError, 'incomplete'):
                cases.decode(self.case, b'\0' * bad)
        with self.assertRaisesRegex(ValueError, 'incomplete'):
            cases.decode(self.case, b'\0' * (4 * len(self.case['steps']) * len(self.case['inputs'])))
        observed = cases.evaluate(self.case)
        self.assertIsNone(cases.compare(self.case, observed))
        for bad in ([], observed[:-1], observed + [observed[0]]):
            with self.subTest(rows=len(bad)), self.assertRaisesRegex(ValueError, 'shape'):
                cases.compare(self.case, bad)
        short = copy.deepcopy(observed)
        short[0][1].pop()
        with self.assertRaisesRegex(ValueError, 'shape'):
            cases.compare(self.case, short)

    def test_missing_tools_and_identity_drift(self):
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp) / 'missing'
            receipt = run.capture(bundle, self.case, 'none', MISSING, MISSING, 10)
            self.assertEqual([receipt['results'][b]['status'] for b in ('clif', 'wasm')], ['unavailable'] * 2)
            with patch.object(cases, 'generate', side_effect=AssertionError('replay must not generate')):
                self.assertEqual(run.replay(bundle), receipt)
            with self.assertRaisesRegex(ValueError, 'driver identity'):
                run.replay(bundle, {'driver': sys.executable})
            with self.assertRaisesRegex(ValueError, 'clang identity'):
                run.replay(bundle, {'clang': sys.executable})
            (bundle / 'inputs.bin').write_bytes(b'invalid')
            with self.assertRaisesRegex(ValueError, 'artifact inventory'):
                run.replay(bundle)

    def test_dependency_remapping(self):
        case = cases.generate(1, 5, 2)
        case['steps'][3]['args'] = [3, 1]
        self.assertEqual(reduce.dependencies(case, 3), {1, 3})
        self.assertEqual(reduce.select_steps(case, [1, 3])['steps'][1]['args'], [2, 1])
        self.assertIsNone(reduce.select_steps(case, [3]))

    def test_reduction_witness_keeps_backend_and_class(self):
        fault = {'step': 1, 'operation': 'lt_s', 'lane': 2}
        receipt = {'results': {'clif': {'status': 'wrong_lanes', 'failure': fault},
                               'wasm': {'status': 'match'}}}
        signature = reduce.witness(receipt, 'clif', [4, 9])
        self.assertEqual(signature, {'backend': 'clif', 'class': 'wrong_lanes', 'step': 9,
                                     'operation': 'lt_s', 'lane': 2})
        self.assertIsNone(reduce.witness(receipt, 'wasm', [4, 9]))
        changed = copy.deepcopy(receipt)
        changed['results']['clif']['failure']['lane'] = 3
        self.assertNotEqual(reduce.witness(changed, 'clif', [4, 9]), signature)
        changed['results']['clif']['status'] = 'incomplete_output'
        self.assertIsNone(reduce.witness(changed, 'clif', [4, 9]))

    def test_native_projection_and_remark_identity(self):
        count, maps = native.project(self.case)
        text, locations = native.source(maps, 'none')
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp)
            (bundle / 'native-inputs.bin').write_bytes(native.stream(count, maps))
            (bundle / 'maps.c').write_text(text)
            (bundle / 'harness.o').write_bytes(b'harness')
            (bundle / 'optimized.o').write_bytes(b'object')
            (bundle / 'optimized.exe').write_bytes(b'executable')
            (bundle / 'optimized.yaml').write_bytes(b'--- !Passed\n')
            binding = {'source_sha256': run.sha(bundle / 'maps.c'),
                       'harness_object_sha256': run.sha(bundle / 'harness.o'),
                       'status': 'ok', 'locations': locations,
                       'builds': {'optimized': {'status': 'ok',
                                                'executable_sha256': run.sha(bundle / 'optimized.exe'),
                                                'object_sha256': run.sha(bundle / 'optimized.o'),
                                                'remarks_sha256': '0' * 64},
                                  'scalar': {'status': 'unavailable'}}}
            parser = {'status': 'unavailable'}
            with self.assertRaisesRegex(ValueError, 'stale optimized remark'):
                run.native_run(bundle, self.case, binding, parser, 10, save=False)
            binding['builds']['optimized']['remarks_sha256'] = run.sha(bundle / 'optimized.yaml')
            (bundle / 'maps.c').write_text('changed')
            with self.assertRaisesRegex(ValueError, 'native source changed'):
                run.native_run(bundle, self.case, binding, parser, 10, save=False)
            (bundle / 'maps.c').write_text(text)
            (bundle / 'native-inputs.bin').write_bytes(b'bad')
            with self.assertRaisesRegex(ValueError, 'projection words changed'):
                run.native_run(bundle, self.case, binding, parser, 10, save=False)

    def test_native_tail_and_guard_checks(self):
        count, maps = native.project(self.case)
        words = count + 2 * native.GUARD
        sentinel = [0xdead0000 + j for j in range(words)]

        def payload(change=None):
            data = bytearray()
            for index, mapping in enumerate(maps):
                for prefix in range(count + 1):
                    row = [*sentinel[:2], *mapping['expected'][:prefix], *sentinel[prefix + 2:]]
                    if change is not None and (index, prefix) == change[:2]:
                        row[change[2]] ^= change[3]
                    data.extend(struct.pack(f'<{words}I', *row))
            return bytes(data)

        self.assertIsNone(native.compare(count, maps, payload()))
        self.assertEqual(native.compare(count, maps, payload((0, 3, 5, 1))),
                         {'step': maps[0]['step'], 'operation': maps[0]['operation'],
                          'prefix': 3, 'index': 3, 'lane': 3, 'region': 'suffix',
                          'expected': sentinel[5], 'actual': sentinel[5] ^ 1})
        self.assertEqual(native.compare(count, maps, payload((0, 0, 0, 1)))['region'], 'left_guard')
        self.assertEqual(native.compare(count, maps, payload((0, 0, count + 2, 1)))['region'], 'right_guard')
        for bad in (payload()[:-4], payload() + b'\0' * 4):
            with self.assertRaisesRegex(ValueError, 'incomplete'):
                native.compare(count, maps, bad)

    @unittest.skipUnless(run.pilot_identity()['status'] == 'ok', 'the pilot remark parser needs PyYAML')
    def test_exact_loop_claim_needs_one_passed_remark(self):
        count, maps = native.project(self.case)
        text, locations = native.source(maps, 'none')
        location = locations[0]
        record = ('--- !Passed\nPass: loop-vectorize\nName: Vectorized\n'
                  f'Function: {location["function"]}\n'
                  f'DebugLoc: {{File: maps.c, Line: {location["line"]}, Column: {location["column"]}}}\n'
                  'Args:\n  - VectorizationFactor: 4\n  - InterleaveCount: 1\n...\n')
        results = {'optimized': {'status': 'match'}, 'scalar': {'status': 'match'}}
        with tempfile.TemporaryDirectory() as tmp:
            bundle = Path(tmp)
            (bundle / 'maps.c').write_text(text)
            binding = {'source': str((bundle / 'maps.c').resolve()), 'cwd': str(bundle),
                       'builds': {'optimized': {'status': 'ok'}, 'scalar': {'status': 'ok'}},
                       'locations': locations}
            classify = run.classifier(run.pilot_identity())

            def claims(optimized, scalar=''):
                (bundle / 'optimized.yaml').write_text(optimized)
                control = bundle / 'scalar.yaml'
                if scalar is None:
                    if control.exists():
                        control.unlink()
                else:
                    control.write_text(scalar)
                return native.remark_summary(classify, bundle, binding, results, locations)

            self.assertEqual(claims(record)['claims'], 1)
            self.assertEqual(claims(record)['loops'][0]['reports']['optimized']['status'], 'vectorized')
            nearby = record.replace(f'Line: {location["line"]}', f'Line: {location["line"] + 1}')
            self.assertEqual(claims(nearby)['loops'][0]['reports']['optimized']['status'], 'not-recorded')
            self.assertEqual(claims(nearby)['claims'], 0)
            self.assertEqual(claims(record + record)['loops'][0]['reports']['optimized']['status'], 'unverified')
            self.assertEqual(claims(record + record)['claims'], 0)
            self.assertEqual(claims('')['loops'][0]['reports']['optimized']['status'], 'not-recorded')
            self.assertEqual(claims('')['claims'], 0)
            narrow = record.replace('Factor: 4', 'Factor: 1')
            self.assertEqual(claims(narrow)['loops'][0]['reports']['optimized']['status'], 'unverified')
            self.assertEqual(claims(record, None)['claims'], 0)
            self.assertEqual(claims(record, record)['claims'], 0)
            (bundle / 'optimized.yaml').unlink()
            summary = native.remark_summary(classify, bundle, binding, results, locations)
            self.assertEqual(summary['loops'][0]['reports']['optimized']['status'], 'not-recorded')
            self.assertEqual(summary['claims'], 0)

    def test_runner_maps_capability_errors_without_lanes(self):
        script = ('#!/usr/bin/env python3\n'
                  'import sys\n'
                  "if '--version' in sys.argv[1:]:\n"
                  "    print('stub-explicit-simd/1')\n"
                  '    raise SystemExit(0)\n'
                  "mode = sys.argv[2] if len(sys.argv) > 2 else ''\n"
                  "errors = {'no-simd': 'feature_rejected',\n"
                  "          'engine-no-simd': 'engine_rejected',\n"
                  "          'invalid-wasm': 'invalid_emission'}\n"
                  'if mode in errors:\n'
                  "    print('Error: ' + errors[mode] + ': stub', file=sys.stderr)\n"
                  '    raise SystemExit(1)\n'
                  "sys.stdout.buffer.write(b'\\0' * 4)\n")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / 'stub-driver'
            path.write_text(script)
            path.chmod(0o755)
            identity = run.tool(str(path), 10)
            self.assertEqual(identity['status'], 'ok')
            bundle = root / 'bundle'
            bundle.mkdir()
            for mode, status in (('no-simd', 'feature_rejected'),
                                 ('engine-no-simd', 'engine_rejected'),
                                 ('invalid-wasm', 'invalid_emission'),
                                 ('emit', 'incomplete_output')):
                with self.subTest(mode=mode):
                    result, command = run.explicit(bundle, 'wasm', mode, identity, 10, self.case, save=True)
                    self.assertEqual(result['status'], status)
                    self.assertNotIn('lanes', result)
                    self.assertEqual(command[-2:], [mode, str(bundle)])

    def test_reduction_predicate_rejects_drift(self):
        fault = {'step': 0, 'operation': 'add', 'lane': 3, 'prefix': 3, 'region': 'suffix'}
        receipt = {'results': {'native': {'semantics': {'optimized': {'status': 'wrong_words', 'failure': fault},
                                                       'scalar': {'status': 'match'}},
                                          'loops': [{'step': 0, 'exact_loop_predicate': True}]}}}
        predicate = reduce.witness(receipt, 'optimized', [7])
        self.assertEqual(predicate['step'], 7)
        for key, value in [('lane', 0), ('region', 'written'), ('prefix', 7)]:
            changed = copy.deepcopy(receipt)
            changed['results']['native']['semantics']['optimized']['failure'][key] = value
            self.assertNotEqual(reduce.witness(changed, 'optimized', [7]), predicate)
        receipt['results']['native']['loops'][0]['exact_loop_predicate'] = False
        self.assertIsNone(reduce.witness(receipt, 'optimized', [7]))


@unittest.skipUnless(DRIVER.is_file(), 'build the pinned explicit SIMD driver first')
class ExplicitTests(unittest.TestCase):
    def test_explicit_controls_and_replay_reduction(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            case = cases.load(FIXTURE)
            for control, wasm_status in (('none', 'match'), ('wrong-shuffle', 'wrong_lanes'),
                                         ('no-simd', 'feature_rejected'), ('engine-no-simd', 'engine_rejected'),
                                         ('invalid-wasm', 'invalid_emission')):
                with self.subTest(control=control):
                    bundle = root / control
                    receipt = run.capture(bundle, case, control, str(DRIVER), MISSING, 30)
                    clif, wasm = (receipt['results'][b] for b in ('clif', 'wasm'))
                    self.assertEqual(wasm['status'], wasm_status)
                    self.assertEqual(clif['status'], 'wrong_lanes' if control == 'wrong-shuffle' else 'match')
                    if control == 'wrong-shuffle':
                        self.assertEqual(clif['failure'], wasm['failure'])
                        self.assertEqual((wasm['failure']['step'], wasm['failure']['lane']), (0, 0))
                    if control in run.WASM_CONTROLS:
                        self.assertNotIn('lanes', wasm)
                        self.assertIn('program.wasm', receipt['artifacts'])
                    if control == 'none':
                        for name in ('program.clif', 'program.code', 'program.wasm',
                                     'clif-target.json', 'wasm-target.json',
                                     'clif.stdout', 'wasm.stdout'):
                            self.assertIn(name, receipt['artifacts'])
                    with patch.object(cases, 'generate', side_effect=AssertionError('replay must not generate')):
                        self.assertEqual(run.replay(bundle), receipt)
            self.assertEqual((root / 'none/program.wasm').read_bytes(), (root / 'no-simd/program.wasm').read_bytes())
            original, reduced = root / 'wrong-shuffle', root / 'reduced'
            with patch.object(cases, 'generate', side_effect=AssertionError('replay must not generate')):
                receipt = reduce.reduce_bundle(original, reduced, 'wasm', 18)
                self.assertEqual(receipt, run.replay(reduced))
            case = cases.load(reduced / 'case.json')
            self.assertEqual((case['size'], len(case['inputs'])), (1, 1))
            self.assertEqual(receipt['results']['wasm']['failure']['lane'], 0)


@unittest.skipUnless(shutil.which(CLANG), 'Clang is not available')
class NativeTests(unittest.TestCase):
    def test_native_semantics_and_tail(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for control in ('none', 'wrong-tail'):
                bundle = root / control
                receipt = run.capture(bundle, cases.load(FIXTURE), control, MISSING, CLANG, 30)
                result = receipt['results']['native']
                self.assertEqual(result['semantics']['scalar']['status'], 'match')
                if control == 'none':
                    self.assertEqual(result['semantics']['optimized']['status'], 'match')
                else:
                    self.assertEqual(result['claims'], 0)
                    wrong = result['semantics']['optimized']['failure']
                    self.assertEqual((wrong['prefix'], wrong['region'], wrong['index']), (3, 'suffix', 3))
                self.assertEqual(run.replay(bundle), receipt)

    def test_native_loop_identity_and_stale_stream(self):
        if run.pilot_identity()['status'] != 'ok':
            self.skipTest('native vector batch pilot parser and PyYAML are prerequisites')
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            case = cases.load(FIXTURE)
            good = run.capture(root / 'good', case, 'none', MISSING, CLANG, 30)['results']['native']['loops'][0]
            if good['reports']['optimized']['status'] == 'not-recorded':
                self.skipTest('Clang did not vectorize this loop on the recorded target')
            self.assertTrue(good['vectorization_claim'])
            bundle = root / 'wrong-loop'
            receipt = run.capture(bundle, case, 'wrong-loop', MISSING, CLANG, 30)
            report = receipt['results']['native']['loops'][0]
            self.assertFalse(report['vectorization_claim'])
            self.assertEqual(report['reports']['optimized']['status'], 'not-recorded')
            self.assertEqual(report['reports']['optimized']['nearby']['status'], 'vectorized')
            self.assertTrue(all(r['status'] == 'match' for r in receipt['results']['native']['semantics'].values()))
            record = bundle / 'optimized.yaml'
            record.write_bytes((root / 'good/optimized.yaml').read_bytes())
            receipt['artifacts'] = run.artifacts(bundle)
            run.put(bundle / 'receipt.json', receipt)
            with self.assertRaisesRegex(ValueError, 'stale optimized remark'):
                run.replay(bundle)

    def test_complete_remark_stream(self):
        identity = run.pilot_identity()
        if identity['status'] != 'ok':
            self.skipTest('native vector batch pilot parser and PyYAML are prerequisites')
        classify = run.classifier(identity)
        path, cwd = ROOT / 'maps.c', ROOT
        yaml = ('--- !Passed\nPass: loop-vectorize\nName: Vectorized\nFunction: map_0\n'
                'DebugLoc: {File: maps.c, Line: 3, Column: 5}\n'
                'Args:\n  - VectorizationFactor: 4\n  - InterleaveCount: 1\n...\n')
        for text, status in [(yaml, 'vectorized'), ('', 'not-recorded'), (yaml + yaml, 'unverified'),
                             (yaml + '--- [', 'unverified'), (yaml.replace('Line: 3', 'Line: 4'), 'not-recorded'),
                             (yaml.replace('Factor: 4', 'Factor: 1'), 'unverified')]:
            self.assertEqual(classify(text, path, cwd, 'map_0', 3, 5)['status'], status)


if __name__ == '__main__':
    unittest.main()

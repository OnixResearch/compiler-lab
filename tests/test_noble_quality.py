import json
from pathlib import Path
import tempfile
import unittest

from validation.noble_quality import run


FIXTURE = Path(__file__).parent / 'fixtures/optimization-pilot/noble'

class NobleQuality(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.graph = self.store('held', (FIXTURE / 'artifacts/foldable.graph').read_bytes())
        self.module = self.store('original.ll', b'synthetic original module')
        self.source = self.store('source', b'source')
        self.contract = {
            'kind': run.KIND, 'target': run.TARGET, 'budget': run.BUDGET,
            'training': {'train': {'family': 'training', 'graph': self.store('train', b'train')}},
            'holdout': {'held': {'family': 'held', 'graph': self.graph}},
            'strategies': {name: {'revision': name, 'budget': dict(run.BUDGET),
                                  'rules': self.store(name, name.encode())}
                           for name in run.STRATEGIES},
            'source': [self.source], 'measurement': run.MEASUREMENT,
            'tools': {name: self.store(name, name.encode())
                      for name in ('alive-tv', 'opt', 'llc', 'clang', 'compiler-lab')},
            'workload': self.store('workload', b'workload'), 'build': self.store('build', b'build'),
        }

    def store(self, path, value):
        data = value if isinstance(value, bytes) else json.dumps(value).encode()
        (self.root / path).write_bytes(data)
        return {'path': path, 'sha256': run.sha(data)}

    def proposal(self, name, code, samples, *, omit=None, host='test-host', rule=None):
        terms = {key: self.contract[key] for key in
                 ('budget', 'target', 'tools', 'build', 'workload', 'measurement')}
        terms.update(input=self.graph['sha256'], strategy=self.contract['strategies'][name])
        artifacts = {key: self.store(name + key, (name + key).encode())
                     for key in ('module', 'optimized', 'object')}
        artifacts['graph'] = self.store(name + 'graph',
            (FIXTURE / 'artifacts/foldable-rewritten.graph').read_bytes())
        certificate = json.loads((FIXTURE / 'pair/certificate.json').read_bytes())
        if rule:
            certificate['steps'][0]['rule'] = rule
        artifacts['certificate'] = self.store(name + 'certificate', certificate)
        obj = artifacts['object']['sha256']
        machine = {'hex': code.hex(), 'bytes': len(code), 'sha256': run.sha(code),
                   'object_sha256': obj, 'format': 'elf-x86_64-relocatable',
                   'symbol': 'noble_i64', 'relocations': 0}
        timing = {'host': host, 'samples_ns': samples, 'object_sha256': obj,
                  'workload_sha256': self.contract['workload']['sha256'],
                  'measurement': run.MEASUREMENT}
        checks = {}
        for key, (status, endpoints) in run.relations(self.graph['sha256'], self.module['sha256'],
                {key: ref['sha256'] for key, ref in artifacts.items()}).items():
            if key == omit:
                continue
            claim = {'relation': key, 'status': status, 'endpoints': endpoints, 'terms': terms}
            if key == 'native-artifact':
                claim.update(machine_code=machine, timing=timing)
            checks[key] = {'status': status, 'endpoints': endpoints,
                           'receipt': self.store(name + key, claim)}
        return {'terms': terms, 'artifacts': artifacts, 'checks': checks,
                'machine_code': machine, 'timing': timing,
                'search': {'status': 'candidate', 'elapsed_ms': 1}}

    def replay(self, greedy=None, inferred=None):
        contract = self.store('contract.json', self.contract)
        evidence = None if greedy is None else self.store('comparison.json', {
            'contract': contract['sha256'], 'graphs': {'held': {'original_module': self.module,
                'strategies': {'greedy': greedy, 'inferred': inferred}}},
        })
        return run.replay(self.root, contract, evidence)

    # r[verify noble_quality.frozen_graphs]
    def test_freeze(self):
        self.assertEqual(self.replay()['status'], 'proofs-unavailable')
        self.contract['holdout']['held']['family'] = 'training'
        with self.assertRaisesRegex(ValueError, 'family overlap'):
            self.replay()
        self.contract['holdout']['held']['family'] = 'held'
        self.contract['strategies']['greedy']['budget']['rounds'] += 1
        with self.assertRaisesRegex(ValueError, 'Unequal strategy'):
            self.replay()
        self.contract['strategies']['greedy']['budget']['rounds'] -= 1
        (self.root / 'source').write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'Changed digest: source'):
            self.replay()

    # r[verify noble_quality.checked_code]
    def test_decisions(self):
        for code, samples, options, expected in [
            (b'x', [1] * 15, {}, 'identical-code'),
            (b'y', list(range(1, 16)), {}, 'overlapping-timings'),
            (b'y', [1] * 15, {}, 'inferred-faster'),
            (b'y', [1] * 15, {'host': 'different'}, 'unresolved-timing'),
            (b'x', [5] * 15, {'omit': 'llvm-reverse'}, 'ineligible'),
            (b'x', [5] * 15, {'rule': 'xor-cancel'}, 'ineligible'),
        ]:
            with self.subTest(expected=expected, options=options):
                g = self.proposal('greedy', b'x', [5] * 15)
                i = self.proposal('inferred', code, samples, **options)
                row = self.replay(g, i)['graphs'][0]
                self.assertEqual(row['decision'], expected)
                if 'omit' in options:
                    self.assertIn(options['omit'], row['strategies']['inferred']['missing'])

    def test_wrong_endpoint_is_not_a_proof(self):
        g = self.proposal('greedy', b'x', [5] * 15)
        i = self.proposal('inferred', b'x', [5] * 15)
        i['checks']['graph-rewrite']['endpoints'][1] = self.graph['sha256']
        row = self.replay(g, i)['graphs'][0]
        self.assertEqual(row['decision'], 'ineligible')
        self.assertIn('graph-rewrite', row['strategies']['inferred']['missing'])

    # r[verify noble_quality.checked_code]
    def test_inferred_xor_rule_is_outside_the_certificate_profile(self):
        greedy = self.proposal('greedy', b'x', [5] * 15)
        inferred = self.proposal('inferred', b'y', [1] * 15,
                                 rule='xor-cancel-shared')
        row = self.replay(greedy, inferred)['graphs'][0]
        self.assertEqual(row['decision'], 'ineligible')
        self.assertIn('unsupported-certificate-profile',
                      row['strategies']['inferred']['missing'])

    def test_retained_fold_and_wrong_fold(self):
        original = (FIXTURE / 'artifacts/foldable.graph').read_bytes()
        candidate = (FIXTURE / 'artifacts/foldable-rewritten.graph').read_bytes()
        certificate = json.loads((FIXTURE / 'pair/certificate.json').read_bytes())
        self.assertTrue(run.replay_fold(original, candidate, certificate))
        certificate['steps'][0]['claimed'] = '0x0000000000000009'
        self.assertFalse(run.replay_fold(original, candidate.replace(b'i64 8', b'i64 9'), certificate))

"""Dashboard tests. Use --fixture DIRECTORY to create an offline browser fixture."""

from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

NIX = Path(__file__).resolve().parents[1] / 'nix'
sys.path.insert(0, str(NIX))
from campaign_history import ingest, query

SCRIPT = NIX / 'render-campaign-dashboard.py'
WORD = 2**64 - 1
HTML = '<script>private-diagnostic-canary</script>'
SOURCE = 'private-source-canary'


def put(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value), encoding='utf-8')
    return path


def observation(backend, outcome, values):
    return dict(backend=backend, phase='execute', outcome=outcome, values=values, note=HTML)


def fixture(root):
    root.mkdir(exist_ok=True)
    reference = observation('c-o0', 'pass', [WORD])
    candidate = observation('c-o2', 'mismatch', [WORD - 1])
    candidate['process'] = dict(status='success', exit_code=0)
    unavailable = observation('other', 'unavailable', None)
    mixed = dict(schema=1, seed=43, expected=[WORD], observations=[unavailable, reference, candidate],
                 outcome='mismatch', passed=False)
    report = dict(schema=1, config=dict(schema=1, lane='c'), seed=42, size=3,
                  requested_cases=3, completed_cases=3, passed_cases=1, failed_cases=1,
                  unverified_cases=1, outcome='mismatch', results=[
                      dict(mixed, seed=42, outcome='pass', passed=True, observations=[reference]),
                      mixed,
                      dict(mixed, seed=44, outcome='unavailable', observations=[unavailable])])
    put(root / 'campaign.json', report)
    reduced = root / 'reductions/case-000001-seed-43'
    source = dict(schema=1, seed=43, inputs=[1], steps=[], description=SOURCE)
    original = dict(source, inputs=[1, 2])
    output = dict(candidate, process=dict(candidate['process'], stdout='18446744073709551614',
                                          stdout_utf8=True,
                                          stderr=HTML + '\n[compiler-lab: output limit reached]\n'))
    final = dict(schema=1, seed=43, expected=[WORD], observations=[reference, output])
    put(reduced / 'original/report.json', mixed)
    put(reduced / 'original/case.json', original)
    put(reduced / 'original/config.json', report['config'])
    put(reduced / 'config.json', report['config'])
    put(reduced / 'case.json', source)
    put(reduced / 'report.json', dict(final, outcome='mismatch', passed=False))
    put(reduced / 'reduction.json', dict(schema=1, success=True, outcome='pass', final_evaluation=2,
        failure=dict(backend='c-o2', phase='execute', outcome='mismatch', exit_code=0, references=['c-o0']),
        attempts=[dict(evaluation=1, accepted=True, case=original),
                  dict(evaluation=2, accepted=True, case=source, report=final)]))
    return report, reduced


def history_fixture(root, report):
    reports = ['campaign.json']
    for i, source_map in enumerate(('map-a', 'map-a', 'map-b'), 1):
        if i == 1:
            path = root / 'campaign.json'
        else:
            path = put(root / f'run-{i}/campaign.json', dict(report, size=i + 3))
            reports.append(str(path.relative_to(root)))
        receipt = put(root / f'measurement-{i}.json', dict(schema=1,
            campaign_sha256=sha256(path.read_bytes()).hexdigest(), run_date=f'2026-01-0{i}',
            compiler=dict(tool='cc', version='1', build='build-a'), target='local', workload='fixed',
            coverage=[dict(metric='lines', unit='lines', scope='compiler', instrumentation='instr-a',
                           source_map=source_map, numerator=i + 5, denominator=10)]))
        ingest(root / 'history.db', path, run_key=f'run-{i}', measurements=receipt)
    put(root / 'history.json', query(root / 'history.db', local_paths=True))
    return ['--history', 'history.json', *(arg for name in reports for arg in ('--report', name))]


def render(root, output, *args):
    return subprocess.run([sys.executable, str(SCRIPT), '--root', str(root), '--out', str(output), *args],
                          capture_output=True, text=True)


class DashboardTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name) / 'evidence'
        self.report, self.reduced = fixture(self.root)

    def run_render(self, output, *args):
        target = self.root.parent / output
        result = render(self.root, target, *args)
        self.assertEqual(result.returncode, 0, result.stderr)
        return target

    def campaign(self, output):
        target = self.run_render(output, '--report', 'campaign.json')
        path, = target.glob('campaign-*.html')
        return path.read_text(encoding='utf-8')

    def test_bound_witness_and_escaped_captures(self):
        html = self.campaign('private')
        self.assertIn('<td>c</td><td>1</td><td>1</td><td>1</td>', html)
        self.assertLess(html.index('Case 0'), html.index('Case 1'))
        self.assertIn('other · execute · unavailable', html)
        self.assertIn('Reduced source (case JSON)', html)
        self.assertIn(SOURCE, html)
        self.assertIn(f'<pre>[{WORD}]</pre>', html)
        self.assertIn(f'<pre>[{WORD - 1}]</pre>', html)
        self.assertIn('Capture unavailable.', html)
        self.assertIn('capture truncated', html)
        self.assertIn('&lt;script&gt;private-diagnostic-canary&lt;/script&gt;', html)
        self.assertNotIn(HTML, html)
        self.assertIn('No history.', (self.root.parent / 'private/index.html').read_text())

    def test_missing_and_mismatched_reduction(self):
        path = self.reduced / 'reduction.json'
        record = json.loads(path.read_bytes())
        path.unlink()
        self.assertIn('Reduction unavailable: retained evidence missing.', self.campaign('missing'))
        record['attempts'][-1]['case']['seed'] = 99
        put(path, record)
        html = self.campaign('mismatch')
        self.assertIn('Reduction unavailable: evidence invalid', html)
        self.assertNotIn(SOURCE, html)

    def test_history_map_change_and_local_report_links(self):
        target = self.run_render('history', *history_fixture(self.root, self.report))
        html = (target / 'index.html').read_text()
        first, second = html.split('<details open id="coverage-2">')
        self.assertIn('map-a', first)
        self.assertIn('map-b', second)
        self.assertEqual(first.count('<td><a href="campaign-'), 2)
        self.assertEqual(second.count('<td><a href="campaign-'), 1)
        self.assertIn('<td>6</td><td>10</td>', first)
        self.assertIn('<td>8</td><td>10</td>', second)
        self.assertNotIn(str(self.root), html)

    def test_public_projection_is_separate_and_digest_bound(self):
        reviewed = self.root / 'reviewed.txt'
        reviewed.write_bytes(b'Reviewed <summary>')
        digest = sha256(reviewed.read_bytes()).hexdigest()
        empty = self.run_render('empty-public', '--public')
        self.assertNotIn('Reviewed', (empty / 'index.html').read_text())
        target = self.run_render('public', '--public', '--reviewed-text', 'reviewed.txt',
                                 '--reviewed-sha256', digest)
        self.assertEqual([p.name for p in target.iterdir()], ['index.html'])
        html = (target / 'index.html').read_text()
        self.assertIn('Reviewed &lt;summary&gt;', html)
        for canary in (SOURCE, 'private-diagnostic-canary', str(self.root), 'c-o2'):
            self.assertNotIn(canary, html)
        reviewed.write_bytes(b'changed after review')
        refused = self.root.parent / 'refused'
        result = render(self.root, refused, '--public', '--reviewed-text', 'reviewed.txt',
                        '--reviewed-sha256', digest)
        self.assertEqual(result.returncode, 2)
        self.assertFalse(refused.exists())
        self.assertIn(SOURCE, (self.reduced / 'case.json').read_text())

    def test_refuses_traversal_symlinks_oversize_and_checkpoint(self):
        outside = self.root.parent / 'outside.txt'
        outside.write_text(SOURCE)
        (self.root / 'link.txt').symlink_to(outside)
        (self.root / 'link-dir').symlink_to(self.root.parent, target_is_directory=True)
        (self.root / 'big.txt').write_bytes(b'x' * (64 * 1024 + 1))
        for path in ('../outside.txt', str(outside), 'link.txt', 'link-dir/outside.txt', 'big.txt'):
            with self.subTest(path=path):
                result = render(self.root, self.root.parent / 'refused', '--public', '--reviewed-text', path,
                                '--reviewed-sha256', sha256(outside.read_bytes()).hexdigest())
                self.assertEqual(result.returncode, 2)
        checkpoint = deepcopy(self.report)
        checkpoint['status'] = 'running'
        put(self.root / 'campaign.json', checkpoint)
        result = render(self.root, self.root.parent / 'refused', '--report', 'campaign.json')
        self.assertEqual(result.returncode, 2)
        self.assertIn('checkpoint', result.stderr)


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--fixture':
        directory = Path(sys.argv[2])
        directory.mkdir()
        root = directory / 'evidence'
        report, _ = fixture(root)
        result = render(root, directory / 'site', *history_fixture(root, report))
        if result.returncode:
            sys.exit(result.stderr)
        reviewed = root / 'reviewed.txt'
        reviewed.write_bytes(b'Reviewed summary: the sample lane has three cases.')
        public = render(root, directory / 'public', '--public', '--reviewed-text', reviewed.name,
                        '--reviewed-sha256', sha256(reviewed.read_bytes()).hexdigest())
        if public.returncode:
            sys.exit(public.stderr)
        print(directory / 'site/index.html')
        print(directory / 'public/index.html')
    else:
        unittest.main()

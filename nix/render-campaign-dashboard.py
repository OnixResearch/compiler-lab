#!/usr/bin/env python3
"""Render final campaigns and an optional campaign-history query as local HTML.

Paths are relative to --root. Place a reducer output at
<report-dir>/reductions/case-000001-seed-42 for case index 1 and seed 42.
For public output, supply only an optional reviewed UTF-8 text file and its
SHA-256. The renderer does not copy reports or artifacts in public mode.
"""

import argparse
from contextlib import ExitStack
from hashlib import sha256
import json
import os
from pathlib import Path
import stat

from campaign_dashboard_template import page, pre, table, text
from campaign_report import parse_campaign_report

JSON_LIMIT = 32 * 1024 * 1024
DISPLAY_LIMIT = 64 * 1024
NOTICE = '\n[compiler-lab: output limit reached]\n'


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Evidence:
    def __init__(self, root):
        self.root = root

    def read(self, name, limit=JSON_LIMIT):
        parts = name.split('/')
        require(not any(part in ('', '.', '..') or '\\' in part or '\x00' in part
                        for part in parts), 'Evidence path must be relative and must not traverse')
        directory = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
        with ExitStack() as stack:
            fd = os.open(self.root, directory)
            stack.callback(os.close, fd)
            for part in parts[:-1]:
                fd = os.open(part, directory, dir_fd=fd)
                stack.callback(os.close, fd)
            fd = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
            with os.fdopen(fd, 'rb') as source:
                info = os.fstat(source.fileno())
                require(stat.S_ISREG(info.st_mode), 'Evidence must be a regular file')
                require(info.st_size <= limit, 'Evidence exceeds the read limit')
                data = source.read(limit + 1)
                require(len(data) <= limit, 'Evidence exceeds the read limit')
                return data

    def json(self, name):
        return json.loads(self.read(name).decode('utf-8'), object_pairs_hook=unique_object)


def unique_object(items):
    result = dict(items)
    require(len(result) == len(items), 'Duplicate JSON key')
    return result


def bounded(value):
    return pre(value[:DISPLAY_LIMIT]) + ('<p>Display truncated.</p>' if len(value) > DISPLAY_LIMIT else '')


def words(values):
    return bounded(json.dumps(values)) if values is not None else '<p>Words unavailable.</p>'


def captures(observation):
    def process(label, record):
        if not isinstance(record, dict):
            return ''
        parts = []
        for stream in ('stdout', 'stderr'):
            value = record.get(stream)
            status = ''
            if not isinstance(value, str):
                value = 'Unavailable'
            elif value.endswith(NOTICE):
                status = ' (capture truncated)'
            elif record.get(f'{stream}_utf8') is not True:
                status = ' (capture encoding unverified or not UTF-8)'
            parts.append(f'<h5>{label} {stream}{status}</h5>' + bounded(value))
        return ''.join(parts)

    rust = observation.get('rust_run')
    rust = rust if isinstance(rust, dict) else {}
    return (process('Process', observation.get('process'))
            + process('Build', observation.get('compile_process'))
            + process('Rust build', rust.get('build'))
            + process('Rust execution', rust.get('execution')) or '<p>Capture unavailable.</p>')


def valid_words(value):
    return isinstance(value, list) and bool(value) and all(type(x) is int and 0 <= x < 2**64 for x in value)


def candidate_identity(observation, target):
    if any(observation[field] != target[field] for field in ('backend', 'phase', 'outcome')):
        return False
    process = observation.get('process')
    if process is None:
        rust = observation.get('rust_run')
        if isinstance(rust, dict):
            process = rust.get('build' if target['phase'] == 'build' else 'execution')
    return (isinstance(process, dict) and process.get('status') == 'success'
            and 'exit_code' in process and process['exit_code'] == target['exit_code'])


def reduction(evidence, prefix, report, case):
    key = f'case-{case.index:06}-seed-{case.seed}'
    base = f'{prefix}reductions/{key}/'
    try:
        record = evidence.json(base + 'reduction.json')
        require(type(record['schema']) is int and record['schema'] == 1
                and record['success'] is True and record['outcome'] == 'pass',
                'No successful schema-1 reduction')
        original = evidence.json(base + 'original/report.json')
        require(original == case.raw, 'Original report does not match this case')
        require(evidence.json(base + 'original/config.json') == report.raw['config']
                and evidence.json(base + 'config.json') == report.raw['config'],
                'Reduction configuration does not match the campaign')
        target = record['failure']
        require(target['outcome'] in ('mismatch', 'oracle_disagreement')
                and any(candidate_identity(obs.raw, target) for obs in case.observations),
                'No matching original comparison')
        final = record['final_evaluation']
        require(type(final) is int and final > 0, 'Final evaluation unavailable')
        attempt, = [item for item in record['attempts'] if item['evaluation'] == final]
        initial, = [item for item in record['attempts'] if item['evaluation'] == 1]
        original_source = evidence.json(base + 'original/case.json')
        require(initial['accepted'] is True and original_source == initial['case']
                and original_source['seed'] == case.seed, 'Original case identity differs')
        source = evidence.json(base + 'case.json')
        comparison = attempt['report']
        require(attempt['accepted'] is True and source == attempt['case']
                and source['seed'] == case.seed and comparison['seed'] == case.seed
                and comparison['schema'] == case.raw['schema'], 'Reduced case identity differs')
        retained = evidence.json(base + 'report.json')
        require(all(retained[k] == comparison[k] for k in ('schema', 'seed', 'expected', 'observations')),
                'Retained comparison differs from the final evaluation')
        expected = comparison['expected']
        candidate, = [obs for obs in comparison['observations'] if candidate_identity(obs, target)]
        observed = candidate['values']
        require(valid_words(expected) and valid_words(observed) and len(expected) == len(observed)
                and expected != observed, 'Exact comparison words unavailable')
        references = target['references']
        require(isinstance(references, list) and references and len(set(references)) == len(references)
                and target['backend'] not in references, 'Reference identities unavailable')
        panels = []
        for backend in references:
            require(isinstance(backend, str) and backend, 'Invalid reference identity')
            reference, = [obs for obs in comparison['observations'] if obs['backend'] == backend
                          and obs['outcome'] == 'pass' and obs.get('values') == expected
                          and valid_words(obs['values'])]
            panels.append(f'<h4>{text(backend)}</h4>' + words(reference['values']) + captures(reference))
    except FileNotFoundError:
        return '<p>Reduction unavailable: retained evidence missing.</p>'
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError):
        return '<p>Reduction unavailable: evidence invalid, refused, or incomplete.</p>'
    return ('<div class="panels"><section><h3>Reduced source (case JSON)</h3>'
            + bounded(json.dumps(source, indent=2)) + '</section><section><h3>Reference output</h3>'
            + ''.join(panels) + '</section><section><h3>Candidate output</h3>'
            + f'<h4>{text(candidate["backend"])}</h4>' + words(observed) + captures(candidate)
            + '</section></div>')


def campaign_page(evidence, name, digest, report):
    prefix = name[:-len('campaign.json')]
    counts = report.counts
    body = [f'<p>Final report SHA-256: <code>{digest}</code></p>',
            f'<p>Recorded outcome: {text(report.outcome)}</p>',
            table(('Lane', 'Passed', 'Failed', 'Unresolved'),
                  [(text(report.lane), counts.passed, counts.failed, counts.unverified)])]
    for case in report.cases:
        body.append(f'<article><h2>Case {case.index} · Seed {case.seed}</h2>'
                    f'<p>Recorded: {text(case.recorded_outcome)}. Projected: {text(case.outcome)}.</p>')
        if case.detail:
            body.append(bounded(case.detail))
        body.append('<details><summary>Backend observations</summary><h3>Expected words</h3>' + words(case.expected))
        for obs in case.observations:
            body.append(f'<h4>{text(obs.backend)} · {text(obs.phase)} · {text(obs.outcome)}</h4>'
                        + bounded(obs.note) + words(obs.values) + captures(obs.raw))
        body.append('</details>')
        if case.category in ('failure', 'error'):
            body.append(reduction(evidence, prefix, report, case))
        body.append('</article>')
    return page('Final campaign', ''.join(body))


def report_link(label, digest, pages):
    label = text(label)
    return f'<a href="{pages[digest]}">{label}</a>' if digest in pages else label


def history_page(snapshot, pages):
    body = ['<h2>Local campaign pages</h2><ul>']
    body.extend(f'<li>{report_link(digest, digest, pages)}</li>' for digest in pages)
    body.append('</ul>')
    if snapshot is None:
        return page('Campaign history', ''.join(body) + '<p>No history.</p>')
    require(isinstance(snapshot, dict) and type(snapshot.get('schema')) is int
            and snapshot['schema'] == 1, 'Unsupported history query schema')
    runs = snapshot['runs']
    require(isinstance(runs, list), 'History runs must be an array')
    digests = {run['run_key']: run['provenance'].get('report', {}).get('sha256') for run in runs}
    if not runs:
        body.append('<p>No history.</p>')
    sections = []
    for kind in ('coverage', 'duration'):
        series = snapshot['series'][kind]
        require(isinstance(series, list), 'History series must be an array')
        for index, group in enumerate(series, 1):
            anchor = f'{kind}-{index}'
            label = f'{kind.title()} series {index}'
            identity = group['identity']
            fields = ('numerator', 'denominator', 'unit') if kind == 'coverage' else ('value', 'unit')
            rows = [(text(point['run_date']), report_link(point['run_key'], digests.get(point['run_key']), pages),
                     *(text(point[key]) for key in fields)) for point in group['points']]
            sections.append((anchor, label, pre(json.dumps(identity, indent=2))
                             + table(('Date', 'Run', *(key.title() for key in fields)), rows)))
    if sections:
        body.append('<nav aria-label="Series selection"><ul>')
        body.extend(f'<li><a href="#{anchor}">{label}</a></li>' for anchor, label, _ in sections)
        body.append('</ul></nav>')
        body.extend(f'<details open id="{anchor}"><summary>{label}</summary>{content}</details>'
                    for anchor, label, content in sections)
    elif runs:
        body.append('<p>No comparable history series.</p>')
    return page('Campaign history', ''.join(body))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--root', required=True, type=Path, help='Selected evidence root')
    parser.add_argument('--out', required=True, type=Path, help='New output directory')
    parser.add_argument('--report', action='append', default=[], help='Relative final campaign.json path')
    parser.add_argument('--history', help='Relative campaign-history query JSON path')
    parser.add_argument('--public', action='store_true', help='Create a separate public page')
    parser.add_argument('--reviewed-text', help='Relative path of a reviewed UTF-8 projection')
    parser.add_argument('--reviewed-sha256', help='SHA-256 of the exact reviewed bytes')
    args = parser.parse_args(argv)
    evidence = Evidence(args.root)
    try:
        if args.public:
            require(not args.report and not args.history, 'Public mode does not accept private inputs')
            require(bool(args.reviewed_text) == bool(args.reviewed_sha256), 'Supply both reviewed path and digest')
            content = '<p>Private evidence withheld.</p>'
            if args.reviewed_text:
                data = evidence.read(args.reviewed_text, DISPLAY_LIMIT)
                require(sha256(data).hexdigest() == args.reviewed_sha256, 'Reviewed bytes do not match the digest')
                content += '<h2>Reviewed text</h2>' + pre(data.decode('utf-8'))
            files = {'index.html': page('Public campaign summary', content)}
        else:
            require(not args.reviewed_text and not args.reviewed_sha256, 'Reviewed inputs require --public')
            require(args.report or args.history, 'Select a final report or history query')
            files, pages = {}, {}
            for name in args.report:
                require(name.split('/')[-1] == 'campaign.json', 'Select a final campaign.json')
                data = evidence.read(name)
                digest = sha256(data).hexdigest()
                filename = f'campaign-{digest}.html'
                if digest not in pages:
                    pages[digest] = filename
                    files[filename] = campaign_page(evidence, name, digest, parse_campaign_report(data))
            snapshot = evidence.json(args.history) if args.history else None
            require(not args.history or snapshot is not None, 'History query must not be null')
            files['index.html'] = history_page(snapshot, pages)
        args.out.mkdir()
        for name, content in files.items():
            with (args.out / name).open('x', encoding='utf-8') as target:
                target.write(content)
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError) as error:
        parser.exit(2, f'{parser.prog}: {error}\n')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())

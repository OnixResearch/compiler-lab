"""Project each lane-wise step into a separate scalar map."""

import struct
from collections import Counter
from pathlib import Path

from cases import evaluate

GUARD = 2

EXPRESSIONS = {
    'add': 'a[i] + b[i]',
    'xor': 'a[i] ^ b[i]',
    'lt_s': '0u - ((a[i] ^ UINT32_C(0x80000000)) < (b[i] ^ UINT32_C(0x80000000)))',
    'bitselect': '(a[i] & m[i]) | (b[i] & ~m[i])',
}
SIGNATURE = ('uint32_t *restrict out, uint32_t *restrict scratch, '
             'const uint32_t *restrict a, const uint32_t *restrict b, '
             'const uint32_t *restrict m, size_t n, unsigned fault')


def project(case):
    oracle = evaluate(case)
    count = len(oracle) * 4
    maps = []
    for step, instr in enumerate(case['steps']):
        operation = instr['op']
        if operation not in EXPRESSIONS:
            continue
        streams = [[], [], []]
        words = []
        for inputs, row in zip(case['inputs'], oracle):
            values = inputs + row
            for stream, ref in zip(streams, instr['args']):
                stream.extend(values[ref])
            words.extend(row[step])
        if len(instr['args']) == 2:
            streams[2] = [0] * count
        maps.append({'step': step, 'operation': operation, 'streams': streams, 'expected': words})
    return count, maps


def stream(count, maps):
    data = bytearray(struct.pack('<II', len(maps), count))
    for mapping in maps:
        for words in mapping['streams']:
            data.extend(struct.pack(f'<{count}I', *words))
    return bytes(data)


def source(maps, control):
    lines = ['#include <stddef.h>', '#include <stdint.h>']
    locations = []
    for i, mapping in enumerate(maps):
        function = f'map_{i}'
        lines.append(f'__attribute__((noinline)) void {function}({SIGNATURE}) {{')
        nearby = None
        if i == 0 and control == 'wrong-loop':
            nearby = len(lines) + 1
            lines += ['    for (size_t i = 0; i < n; ++i) scratch[i] = a[i] ^ b[i];',
                      '#pragma clang loop vectorize(disable) interleave(disable)']
        location = {'function': function, 'line': len(lines) + 1, 'column': 5,
                    'step': mapping['step'], 'operation': mapping['operation']}
        if nearby:
            location['nearby_line'] = nearby
        locations.append(location)
        lines.append(f'    for (size_t i = 0; i < n; ++i) out[i] = {EXPRESSIONS[mapping["operation"]]};')
        if i == 0 and control == 'wrong-tail':
            lines.append('    if (fault && n == 3) out[n] ^= UINT32_C(1);')
        lines.append('}')
    lines += [f'void dispatch(unsigned map, {SIGNATURE}) {{', '    switch (map) {']
    for i in range(len(maps)):
        lines.append(f'    case {i}: map_{i}(out, scratch, a, b, m, n, fault); break;')
    lines += ['    }', '}', '']
    return '\n'.join(lines), locations


def compare(count, maps, data):
    words = count + 2 * GUARD
    if len(data) != len(maps) * (count + 1) * words * 4:
        raise ValueError('incomplete or excess native output')
    sentinel = tuple(0xdead0000 + j for j in range(words))
    rows = iter(struct.iter_unpack(f'<{words}I', data))
    first = None
    for mapping in maps:
        expected = mapping['expected']
        for prefix in range(count + 1):
            for index, actual in enumerate(next(rows)):
                offset = index - GUARD
                if offset < 0:
                    region, target = 'left_guard', sentinel[index]
                elif offset >= count:
                    region, target = 'right_guard', sentinel[index]
                elif offset >= prefix:
                    region, target = 'suffix', sentinel[index]
                else:
                    region, target = 'written', expected[offset]
                if actual != target and first is None:
                    first = {'step': mapping['step'], 'operation': mapping['operation'],
                             'prefix': prefix, 'index': offset, 'lane': offset % 4,
                             'region': region, 'expected': target, 'actual': actual}
    return first


def remark_summary(classify_loop, bundle, binding, results, locations):
    loops = []
    for loc in locations:
        reports = {}
        for mode in ('optimized', 'scalar'):
            record = bundle / f'{mode}.yaml'
            if mode not in binding['builds']:
                report = {'status': 'not-built'}
            elif not record.is_file():
                report = {'status': 'not-recorded'}
            else:
                try:
                    text = record.read_text(encoding='utf-8')
                except UnicodeError:
                    report = {'status': 'unverified'}
                else:
                    args = [text, Path(binding['source']), Path(binding['cwd']), loc['function']]
                    report = classify_loop(*args, loc['line'], loc['column'])
                    if report['status'] == 'vectorized' and (report['width'] <= 1 or report['interleave'] <= 0):
                        report = {'status': 'unverified'}
                    if 'nearby_line' in loc:
                        report = dict(report, nearby=classify_loop(*args, loc['nearby_line'], loc['column']))
            reports[mode] = report
        # A missing or malformed scalar stream cannot prove absence of a pass.
        scalar_record = bundle / 'scalar.yaml'
        # Clang can omit the YAML file when the pass filter has no reports.
        predicate = (reports['optimized']['status'] == 'vectorized' and
                     reports['scalar']['status'] == 'not-recorded' and scalar_record.is_file())
        claims = predicate and all(results.get(mode, {}).get('status') == 'match' for mode in reports)
        loops.append(dict(loc, reports=reports, exact_loop_predicate=predicate, vectorization_claim=claims))
    counts = {mode: dict(Counter(loop['reports'][mode]['status'] for loop in loops))
              for mode in ('optimized', 'scalar')}
    return {'loops': loops, 'remark_counts': counts, 'claims': sum(loop['vectorization_claim'] for loop in loops)}

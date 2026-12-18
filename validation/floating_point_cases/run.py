"""Run with python3 -m validation.floating_point_cases.run."""

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

from validation.wasm_fuzz.observations import ENGINES, FUEL, invoke, run

from . import build
from .cases import PROFILES, classify, encode, generate, predicate, validate, wat, word

TOOLS = build.ROOT / '.tools/wasm-fuzz/bin'
CONTROLS = ('none', 'zero-sign', 'flush', 'narrow-f64', 'swap-fusion', 'quiet-reinterpret')
TIMEOUT = 10


def read_case(data):
    return validate(json.loads(data))


def driver(path, case, operands, policy=None):
    p = run([str(path), str(case['width']), policy or case['policy'], *operands], TIMEOUT)
    prefix = ' '.join(operands) + ' '
    if p['exit'] == 0 and re.fullmatch(prefix + f"[0-9a-f]{{{case['width'] // 4}}}\n", p['stdout']):
        return dict(p, kind='word', value=int(p['stdout'][len(prefix):], 16))
    kind = 'unsupported' if p['exit'] == 77 else p.get('error', 'invalid-result')
    return dict(p, kind=kind)


def signed(x, bits):
    return x if x < 1 << (bits - 1) else x - (1 << bits)


def check_contract(case, backend, control):
    if backend not in ('native', *ENGINES) or control not in CONTROLS:
        raise ValueError('unknown backend or control contract')
    if case['policy'] == 'fused' and backend != 'native':
        raise ValueError('unsupported: scalar Wasm has no strict fused operation')
    if ((control == 'swap-fusion' and case['policy'] not in ('split', 'fused'))
            or (control == 'narrow-f64' and (case['width'], case['policy']) != (64, 'add'))
            or (control == 'quiet-reinterpret' and case['policy'] != 'reinterpret')):
        raise ValueError('control does not apply to this case')


def apply_control(control, actual, case, p, oracle, operands):
    sign = 1 << (case['width'] - 1)
    if control == 'zero-sign' and actual == sign:
        return 0
    if control == 'flush' and 0 < actual & (sign - 1) <= p['fraction']:
        return actual & sign
    if control == 'swap-fusion':
        alt = driver(oracle, case, operands, 'split' if case['policy'] == 'fused' else 'fused')
        if alt['kind'] != 'word':
            raise ValueError('invalid reference: fusion control failed')
        return alt['value']
    if control == 'quiet-reinterpret' and actual & p['exponent'] == p['exponent'] and actual & p['fraction']:
        return actual | p['quiet']
    if control == 'narrow-f64':
        import math
        import struct
        f64 = struct.unpack('>d', actual.to_bytes(8, 'big'))[0]
        if math.isfinite(f64):
            try:
                narrowed = struct.unpack('>f', struct.pack('>f', f64))[0]
            except OverflowError:
                narrowed = math.copysign(math.inf, f64)
            return int.from_bytes(struct.pack('>d', narrowed), 'big')
    return actual


def execute(case, root, settings):
    backend, control = settings['backend'], settings['control']
    check_contract(case, backend, control)
    bits = case['width']
    oracle = root / 'oracle'
    rows = []
    # Complete and validate all reference calls before the first candidate call.
    for operands in case['rows']:
        ref = driver(oracle, case, operands)
        if ref['kind'] != 'word':
            raise ValueError(f"invalid reference: {ref}")
        words = [int(x, 16) for x in operands]
        p = predicate(case, backend, words, ref['value'])
        rows.append(dict(operands=operands, predicate=p, reference=word(ref['value'], bits),
                         reference_process=ref))
    counts = dict(generated=len(rows), excluded=0, executed=0, matched=0, mismatched=0, errors=0)
    for row in rows:
        p, operands = row['predicate'], row['operands']
        if p['id'] == 'excluded-native-nan':
            row['verdict'] = 'excluded'
            counts['excluded'] += 1
            continue
        if backend == 'native':
            obs = driver(root / 'native', case, operands)
        else:
            tools = {k: v['path'] for k, v in settings['tools'].items()}
            args = [signed(int(w, 16), bits) for w in operands]
            obs = invoke(tools, backend, root / 'case.wasm', ('f', args, bits), FUEL, TIMEOUT)
        counts['executed'] += 1
        row['candidate_process'] = obs
        if obs['kind'] != 'word':
            row['verdict'] = 'unsupported' if obs['kind'] == 'unsupported' else 'process-error'
            counts['errors'] += 1
            continue
        raw = obs['value']
        actual = apply_control(control, raw, case, p, oracle, operands)
        result = classify(p, int(row['reference'], 16), actual, bits)
        row.update(raw_actual=word(raw, bits), actual=word(actual, bits), verdict=result)
        counts['matched' if result == 'match' else 'mismatched'] += 1
    return dict(version=1, width=bits, opcode=case['opcode'], policy=case['policy'],
                backend=backend, control=control, counts=counts, rows=rows)


def seal(root, settings):
    files = {p.name: build.pilot.digest(p) for p in sorted(root.iterdir()) if p.is_file()}
    (root / 'manifest.json').write_bytes(encode(dict(version=1, settings=settings, files=files)))


def save_result(root, settings, result):
    (root / 'result.json').write_bytes(encode(result))
    seal(root, settings)


def paths(backend):
    return ['build.json', 'oracle', *(['native'] if backend == 'native' else ['case.wat', 'case.wasm'])]


def copy_artifacts(source, root, names):
    for name in names:
        shutil.copy2(source / name, root / name)


def fresh(data, root, build_dir, backend, tools_dir, control):
    case = read_case(data)
    check_contract(case, backend, control)
    build.check(build_dir, backend == 'native')
    names = [] if backend == 'native' else ['wasm-tools', 'wasmi' if backend == 'wasmi' else 'wasmtime']
    tools = {name: build.identity(tools_dir / name) for name in names}
    root.mkdir(parents=True)
    (root / 'case.json').write_bytes(data)
    copy_artifacts(build_dir, root, ['build.json', 'oracle', *(['native'] if backend == 'native' else [])])
    commands = []
    if backend != 'native':
        (root / 'case.wat').write_text(wat(case))
        tool = tools['wasm-tools']['path']
        commands = [[tool, 'parse', 'case.wat', '-o', 'case.wasm'], [tool, 'validate', 'case.wasm']]
        for command in commands:
            build.command(command, root)
    settings = dict(backend=backend, control=control, tools=tools, commands=commands,
                    fuel=FUEL, timeout=TIMEOUT, target=build.target(),
                    implementation=implementation())
    result = execute(case, root, settings)
    save_result(root, settings, result)
    return result


def implementation():
    files = [Path(__file__), build.LANE / 'cases.py', build.LANE / 'build.py',
             Path(sys.modules[invoke.__module__].__file__)]
    return {p.name: build.pilot.digest(p) for p in files}


def load_bundle(root):
    manifest = json.loads((root / 'manifest.json').read_bytes())
    settings = manifest['settings']
    backend = settings['backend']
    names = {'case.json', 'result.json', *paths(backend)}
    if manifest['version'] != 1 or set(manifest['files']) != names:
        raise ValueError('stale inputs: invalid manifest')
    for name, digest in manifest['files'].items():
        if not (root / name).is_file() or build.pilot.digest(root / name) != digest:
            label = 'invalid reference' if name in ('oracle', 'build.json') else 'stale inputs'
            raise ValueError(f'{label}: retained {name} differs')
    case = read_case((root / 'case.json').read_bytes())
    check_contract(case, backend, settings['control'])
    build.check(root, backend == 'native')
    if (settings['target'] != build.target() or settings['implementation'] != implementation()
            or settings['fuel'] != FUEL or settings['timeout'] != TIMEOUT):
        raise ValueError('tool drift: target, settings or implementation differs')
    expected_tools = set() if backend == 'native' else {
        'wasm-tools', 'wasmi' if backend == 'wasmi' else 'wasmtime'}
    if set(settings['tools']) != expected_tools:
        raise ValueError('stale inputs: invalid engine configuration')
    for tool in settings['tools'].values():
        try:
            current = build.identity(tool['path'])
        except (ValueError, OSError, subprocess.SubprocessError) as exc:
            raise ValueError(f'tool drift: {exc}') from exc
        if current != tool:
            raise ValueError(f"tool drift: {tool['path']}")
    saved = json.loads((root / 'result.json').read_bytes())
    if any(saved[k] != expected for k, expected in dict(
            width=case['width'], opcode=case['opcode'], policy=case['policy'],
            backend=backend, control=settings['control']).items()):
        raise ValueError('stale inputs: result does not bind the case and settings')
    return case, settings, saved


def signature(result):
    return [(r['predicate'], r['reference'], r['verdict']) for r in result['rows']]


def replay(source, out):
    case, settings, saved = load_bundle(source)
    # A replay receipt retains both raw observations. The source bundle stays unchanged.
    result = execute(case, source, settings)
    status = ('inconclusive' if saved['counts']['errors'] or result['counts']['errors'] else
              'reproduced' if signature(saved) == signature(result) else 'changed')
    out.mkdir(parents=True)
    (out / 'replay.json').write_bytes(encode(dict(status=status, saved=saved, replay=result,
                                                source=str(source), settings=settings)))
    return status, result


def failures(result):
    if result['counts']['errors']:
        return []
    return [(i, (row['predicate']['id'], row['verdict'])) for i, row in enumerate(result['rows'])
            if row['verdict'] not in ('match', 'excluded')]


def reduce_bundle(source, out):
    case, settings, saved = load_bundle(source)
    witness = failures(saved)
    if not witness:
        raise ValueError('reduction requires a numeric mismatch without process errors')
    index, defect = witness[0]

    def test(candidate, expected_index):
        for _ in range(2):
            try:
                result = execute(candidate, source, settings)
            except ValueError:
                return None
            if (expected_index, defect) not in failures(result):
                return None
        return result

    if not test(case, index):
        raise ValueError('saved mismatch does not reproduce twice')
    current = dict(case, size=1, rows=[case['rows'][index][:]])
    result = test(current, 0)
    if result is None:
        raise ValueError('isolated mismatch does not reproduce twice')
    # Each accepted change clears one set bit, in descending bit order.
    for arg in range(PROFILES[case['policy']]):
        for bit in reversed(range(case['width'])):
            row = current['rows'][0][:]
            value = int(row[arg], 16)
            if not value & (1 << bit):
                continue
            row[arg] = word(value & ~(1 << bit), case['width'])
            candidate = dict(current, rows=[row])
            observed = test(candidate, 0)
            if observed is not None:
                current, result = candidate, observed
    if current == case:
        raise ValueError('no strictly smaller reproducer')
    out.mkdir(parents=True)
    original, final = out / 'original', out / 'final'
    original.mkdir()
    copy_artifacts(source, original, ['manifest.json', 'case.json', 'result.json', *paths(settings['backend'])])
    final.mkdir()
    copy_artifacts(source, final, paths(settings['backend']))
    (final / 'case.json').write_bytes(encode(current))
    save_result(final, settings, result)
    (out / 'reduction.json').write_bytes(encode(dict(original_row=index, predicate=defect[0], defect=defect[1])))
    return result


def print_summary(result):
    print(result['backend'], result['width'], result['policy'], json.dumps(result['counts'], sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)
    b = sub.add_parser('build')
    b.add_argument('--archive', type=Path, default=build.pilot.DEFAULT_ROOT / 'SoftFloat-3e.zip')
    b.add_argument('--cc', default='cc')
    b.add_argument('--native', action='store_true')
    g = sub.add_parser('generate')
    g.add_argument('--width', type=int, required=True)
    g.add_argument('--policy', choices=PROFILES, required=True)
    g.add_argument('--seed', type=int, required=True)
    g.add_argument('--size', type=int, required=True)
    r = sub.add_parser('run')
    r.add_argument('--case', type=Path, required=True)
    r.add_argument('--build', type=Path, required=True)
    r.add_argument('--backend', choices=('native', *ENGINES), required=True)
    r.add_argument('--tools', type=Path, default=TOOLS)
    r.add_argument('--control', choices=CONTROLS, default='none')
    for name in ('replay', 'reduce'):
        sub.add_parser(name).add_argument('--bundle', type=Path, required=True)
    for command in sub.choices.values():
        command.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    try:
        if args.action == 'build':
            build.build(out, args.archive, args.cc, args.native)
        elif args.action == 'generate':
            data = encode(generate(args.width, args.policy, args.seed, args.size))
            with out.open('xb') as output:
                output.write(data)
        elif args.action == 'run':
            result = fresh(args.case.read_bytes(), out, args.build.resolve(), args.backend,
                           args.tools.resolve(), args.control)
            print_summary(result)
            if any(row['verdict'] == 'unsupported' for row in result['rows']):
                return 3
            return 2 if result['counts']['errors'] else int(bool(result['counts']['mismatched']))
        elif args.action == 'replay':
            status, result = replay(args.bundle.resolve(), out)
            print(status)
            print_summary(result)
            return 0 if status == 'reproduced' else 2
        else:
            print_summary(reduce_bundle(args.bundle.resolve(), out))
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        print(str(exc), file=sys.stderr)
        return 3 if str(exc).startswith('unsupported:') else 2
    return 0


if __name__ == '__main__':
    sys.exit(main())

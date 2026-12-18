"""Build fresh Darwin evidence or replay a retained evidence directory."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys

from emit import DRIVER, kdl, probe, unit
from evidence import edges, pressure, MachO
from graph import TARGET, generate, interpret, require, validate

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'abi_cafe'))
from results import check_report

REGISTERS = [f'x{i}' for i in range(19, 29)]
SEEDS = (2026, 2027)
VARIANTS = ('clean', 'swap-args', 'swap-fields', 'clear-x19')
RECEIPTS = ('transport.json', 'graph-results.json', 'preserved-state.json')


class Unavailable(Exception):
    pass


def dump(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n')


def load(path):
    return json.loads(path.read_text())


def inventory(root):
    return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(root.rglob('*')) if p.is_file() and p != root / 'identity.json'}


def host():
    if (platform.system(), platform.machine()) != ('Darwin', 'arm64'):
        raise Unavailable(f'expected native {TARGET}')


def command(argv, cwd, *, stdin=None, log=None, output=None):
    result = subprocess.run(argv, cwd=cwd, input=stdin, text=True, capture_output=True, timeout=180)
    if log is not None:
        with log.open('a') as f:
            f.write(json.dumps(dict(argv=list(map(str, argv)), cwd=str(cwd), exit=result.returncode,
                                    stdout=result.stdout, stderr=result.stderr)) + '\n')
    if output is not None:
        output.write_text(result.stdout)
    require(result.returncode == 0, f'{argv[0]} exit {result.returncode}: {result.stderr.strip()}')
    return result.stdout


def tools(abi, root):
    selected = {}
    install = abi.parent.parent / '.crates2.json'
    release = 'abi-cafe 1.1.0 (registry+https://github.com/rust-lang/crates.io-index)'
    if not install.is_file():
        raise Unavailable('missing Cargo install metadata for ABI Cafe 1.1.0')
    metadata = load(install).get('installs', {}).get(release, {})
    if metadata.get('target') != TARGET or abi.name not in metadata.get('bins', []):
        raise Unavailable('Cargo metadata does not identify ABI Cafe 1.1.0 for this target')
    shutil.copyfile(install, root / 'abi-cafe-install.json')
    for name in ('cc', 'rustc', 'otool'):
        path = shutil.which(name)
        if path is None:
            raise Unavailable(f'missing {name}')
        selected[name] = Path(path).absolute()
    if not abi.is_file() or not os.access(abi, os.X_OK):
        raise Unavailable(f'missing ABI Cafe 1.1.0 executable: {abi}')
    selected['abi-cafe'] = abi
    rust = command([selected['rustc'], '-vV'], root)
    if f'host: {TARGET}' not in rust.splitlines():
        raise Unavailable(f'rustc must target {TARGET} by default')
    meta = {name: dict(path=str(path), sha256=hashlib.sha256(path.read_bytes()).hexdigest())
            for name, path in selected.items()}
    meta['rustc']['version'] = rust
    meta['cc']['version'] = command([selected['cc'], '--version'], root)
    meta['abi-cafe']['required_release'] = '1.1.0'
    dump(root / 'tools.json', meta)
    return selected


def frozen(case):
    levels = validate(case)
    require(all(levels[c['target']] == levels[i] + 1 for i, n in enumerate(case['nodes']) for c in n['calls']),
            'fixed corpus must alternate languages on every edge')
    audit = interpret(case)[0]['edges']
    nine = next(e for e in audit if e['edge'][0:2] == [1, 0])
    args = nine['args'][7:9]
    fields = nine['result'][:2]
    require(len(args) == 2 and args[0] != args[1] and fields[0] != fields[1], 'control witness is not distinct')
    return dict(shape='diamond' if case['seed'] % 2 else 'chain', levels=list(levels.values()),
                signatures=[dict(symbol=f'gc{i}', params=n['params'], ret=n['ret'])
                            for i, n in enumerate(case['nodes'])],
                edges=[[i, j, c['target']] for i, n in enumerate(case['nodes']) for j, c in enumerate(n['calls'])],
                argument_witness=dict(row=0, caller=1, ordinals=[8, 9], values=args),
                field_witness=dict(row=0, caller=1, fields=['a', 'b'], values=fields),
                layouts=dict(Pair=[16, 8, 0, 8], Triple=[24, 8, 0, 8, 16]),
                manifest=dict(interface='generated.kdl', tests=['generated'], convention='c', repr='c',
                              toolchains=['cc', 'rustc'], pairs=['cc_calls_rustc', 'rustc_calls_cc'],
                              generator='graffiti', writer='harness',
                              functions=[f'gc{i}' for i in range(len(case['nodes']))]))


def compile_graph(case, direction, variant, base, tool, log):
    base.mkdir(parents=True)
    levels = validate(case)
    cc = [tool['cc'], '-arch', 'arm64', '-O2', '-fno-lto', '-fno-optimize-sibling-calls']
    objects = []
    for i in range(len(case['nodes'])):
        rust = bool((levels[i] + direction) % 2)
        stem = f'gc{i}'
        source = stem + ('.rs' if rust else '.c')
        obj = stem + '.o'
        (base / source).write_text(unit(case, i, rust, variant))
        if rust:
            argv = [tool['rustc'], '--edition=2021', '--target', TARGET, '--crate-type=lib',
                    '--emit=obj', '-Copt-level=2', '-Clto=off', '-Cpanic=abort', '-Ccodegen-units=1', source, '-o', obj]
        else:
            argv = [*cc, '-std=c11', '-c', source, '-o', obj]
        command(argv, base, log=log)
        objects.append(obj)
    (base / 'driver.c').write_text(DRIVER)
    (base / 'probe.s').write_text(probe(variant))
    for src in ('driver.c', 'probe.s'):
        obj = src.split('.')[0] + '.o'
        command([*cc, '-c', src, '-o', obj], base, log=log)
        objects.append(obj)
    command([*cc, *objects, '-o', 'graph'], base, log=log)
    command([tool['otool'], '-tv', 'graph'], base, log=log, output=base / 'disassembly.txt')


def rows(stdout, count):
    observed = [line.split() for line in stdout.splitlines()]
    require(len(observed) == count and all(len(r) == 4 and all(x.isascii() and x.isdecimal() for x in r)
                                           for r in observed), 'missing or malformed execution rows')
    parsed = [list(map(int, r)) for r in observed]
    require(all(all(v < 2**64 for v in r[:3]) and r[3] < 2**10 for r in parsed), 'out-of-range observation')
    return parsed


def observations(case, base, variant, expected, stdin, log):
    witnesses = edges(case, base)
    binary = MachO(base / 'graph')
    disasm = (base / 'disassembly.txt').read_text()
    call = witnesses[0]['linked_bl']
    entry = binary.symbols['_gc0']
    target = '_tag_control' if variant == 'clear-x19' else '_gc0'
    probe_calls = list(binary.calls('_probe'))
    require(len(probe_calls) == 1 and probe_calls[0][1] == binary.symbols[target], 'probe call target')
    if target == '_tag_control':
        require([t for _, t in binary.calls(target)] == [entry], 'tag control call target')
    end = min(v for v in binary.symbols.values() if v > entry)
    proof = pressure(disasm, entry, end, call) if variant in ('clean', 'clear-x19') else None
    actual = rows(command([base / 'graph'], base, stdin=stdin, log=log), len(expected))
    differences = [dict(row=i, field='abc'[j], expected=e, actual=a)
                   for i, row in enumerate(actual) for j, (e, a) in enumerate(zip(expected[i], row[:3])) if e != a]
    if variant in ('swap-args', 'swap-fields'):
        require(any(d['row'] == 0 for d in differences), f'{variant}: fixed witness did not detect the control')
    else:
        require(not differences, f'{variant}: graph value disagreement: {differences}')
    tags = [[r for j, r in enumerate(REGISTERS) if row[3] & (1 << j)] for row in actual]
    require(all(t == (['x19'] if variant == 'clear-x19' else []) for t in tags), f'{variant}: register tag disagreement')
    return (dict(actual=[r[:3] for r in actual], differences=differences, edges=witnesses),
            dict(mismatches=tags, pressure=proof, probe_call=dict(site=probe_calls[0][0], target=target)))


def measure(root, log):
    transport, graph, preservation = {}, {}, {}
    for seed in SEEDS:
        key = str(seed)
        base = root / key
        case = load(base / 'case.json')
        require(case['seed'] == seed, 'case seed identity')
        manifest = load(base / 'shapes.json')
        require(manifest == frozen(case) and (base / 'generated.kdl').read_text() == kdl(case), 'frozen shape identity')
        report = load(base / 'abi-cafe.json')
        verdict = check_report(report, manifest['manifest'])
        require(verdict['status'] == 'pass', f'{key}: ABI Cafe report {verdict}')
        transport[key] = verdict
        oracle = interpret(case)
        expect = [row['fields'] for row in oracle]
        stdin = (base / 'inputs.txt').read_text()
        require(stdin == input_text(case), 'input identity')
        graph[key] = dict(inputs=case['inputs'], oracle=oracle, builds={})
        preservation[key] = {}
        for direction in range(2):
            values, state = {}, {}
            for variant in (*VARIANTS, 'clean'):
                g, s = observations(case, base / str(direction) / variant, variant, expect, stdin, log)
                if variant in values:
                    require((g, s) == (values[variant], state[variant]), 'clean sibling replay changed')
                    values['clean-after-controls'], state['clean-after-controls'] = g, s
                else:
                    values[variant], state[variant] = g, s
            graph[key]['builds'][str(direction)] = values
            preservation[key][str(direction)] = state
    return [dict(schema=f'call-abi-v1/{name[:-5]}', target=TARGET, status='pass', cases=data,
                 **({'tested_registers': REGISTERS} if name == RECEIPTS[2] else {}))
            for name, data in zip(RECEIPTS, (transport, graph, preservation), strict=True)]


def input_text(case):
    return ''.join(' '.join(map(str, row)) + '\n' for row in case['inputs'])


def build(root, abi):
    tool = tools(abi, root)
    log = root / 'commands.jsonl'
    for seed in SEEDS:
        base = root / str(seed)
        base.mkdir()
        case = generate(seed)
        dump(base / 'case.json', case)
        dump(base / 'shapes.json', frozen(case))
        (base / 'inputs.txt').write_text(input_text(case))
        (base / 'generated.kdl').write_text(kdl(case))
    for seed in SEEDS:
        base = root / str(seed)
        case = load(base / 'case.json')
        cafe = base / 'cafe'
        cafe.mkdir()
        command([tool['abi-cafe'], '--disable-builtin-tests', '--disable-builtin-rules', '--add-tests', base,
                 '-t', 'generated', '-c', 'c', '-r', 'c', '-l', 'cc,rustc', '-p', 'cc_calls_rustc,rustc_calls_cc',
                 '-g', 'graffiti', '-w', 'harness', '--output-format', 'json'],
                cafe, log=log, output=base / 'abi-cafe.json')
        for direction in range(2):
            for variant in VARIANTS:
                compile_graph(case, direction, variant, base / str(direction) / variant, tool, log)
    for name, receipt in zip(RECEIPTS, measure(root, log), strict=True):
        dump(root / name, receipt)
    dump(root / 'identity.json', inventory(root))


def replay(root):
    require(load(root / 'identity.json') == inventory(root), 'retained artifact identity changed')
    for name, receipt in zip(RECEIPTS, measure(root, None), strict=True):
        require(load(root / name) == receipt, f'{name}: replay differs')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--abi-cafe', type=Path, default=Path('.tools/abi-cafe/bin/abi-cafe'))
    parser.add_argument('--replay', action='store_true')
    args = parser.parse_args()
    root = args.out.resolve()
    try:
        host()
        if args.replay:
            replay(root)
        else:
            root.mkdir(parents=True, exist_ok=False)
            build(root, args.abi_cafe.resolve())
    except Unavailable as error:
        parser.exit(2, f'unavailable: {error}\n')
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f'refused: {error}\n')
    for name in RECEIPTS:
        print(root / name)


if __name__ == '__main__':
    main()

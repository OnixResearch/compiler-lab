#!/usr/bin/env python3
"""Capture, replay, and reduce explicit SIMD evidence bundles."""

import argparse
from collections import Counter
import hashlib
import importlib.util
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys

import cases
import native

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PILOT = ROOT / 'validation/native_vector_batches/remarks.py'
DEFAULT_DRIVER = ROOT / 'target/explicit-simd/release/explicit-simd-driver'
WASM_CONTROLS = ('no-simd', 'engine-no-simd', 'invalid-wasm')
CONTROLS = ('none', 'wrong-shuffle', 'wrong-loop', 'wrong-tail', *WASM_CONTROLS)
DRIVER_STATUSES = ('unsupported_target', 'invalid_emission', 'feature_rejected', 'engine_rejected',
                   'compilation_failed', 'execution_failed', 'identity_drift')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sha(path):
    return digest(path.read_bytes())


def put(path, value):
    path.write_text(json.dumps(value, sort_keys=True, indent=2) + '\n')


def invoke(command, cwd, timeout, data=None):
    try:
        run = subprocess.run(command, cwd=cwd, input=data, stdin=subprocess.DEVNULL if data is None else None,
                             capture_output=True, timeout=timeout, check=False)
    except subprocess.TimeoutExpired as e:
        return {'status': 'timeout'}, e.stdout or b'', e.stderr or b''
    except FileNotFoundError as e:
        return {'status': 'unavailable'}, b'', str(e).encode()
    except OSError as e:
        return {'status': 'execution_failed'}, b'', str(e).encode()
    return {'status': 'ok' if run.returncode == 0 else 'failed', 'exit': run.returncode}, run.stdout, run.stderr


def keep(bundle, name, result):
    status, out, err = result
    if bundle is not None:
        (bundle / f'{name}.stdout').write_bytes(out)
        (bundle / f'{name}.stderr').write_bytes(err)
    return status, out, err


def tool(name, timeout, *, clang=False):
    command = shutil.which(name)
    if command is None:
        return {'requested': name, 'status': 'unavailable'}
    path = Path(command).absolute()
    ident = {'requested': name, 'path': str(path), 'resolved': str(path.resolve()), 'sha256': sha(path)}
    state, stdout, stderr = invoke([str(path), '--version'], ROOT, timeout)
    ident.update(status=state['status'], version=stdout.decode(errors='replace'), version_stderr=stderr.decode(errors='replace'))
    if clang and state['status'] == 'ok':
        state, stdout, stderr = invoke([str(path), '-dumpmachine'], ROOT, timeout)
        ident.update(status=state['status'], target=stdout.decode(errors='replace').strip(),
                     target_stderr=stderr.decode(errors='replace'))
    return ident


def pilot_identity():
    # Native exact-loop evidence needs the pilot parser and PyYAML.
    # Neither dependency is necessary for native numerical observations.
    if not PILOT.is_file():
        return {'status': 'unavailable', 'reason': 'native vector batch pilot remark parser prerequisite'}
    try:
        import yaml
    except ImportError:
        return {'status': 'unavailable', 'reason': 'PyYAML prerequisite', 'pilot_sha256': sha(PILOT)}
    return {'status': 'ok', 'pilot_sha256': sha(PILOT), 'pyyaml': yaml.__version__,
            'pyyaml_sha256': sha(Path(yaml.__file__))}


def classifier(identity):
    if identity['status'] != 'ok':
        return lambda *_: {'status': 'unavailable'}
    spec = importlib.util.spec_from_file_location('explicit_simd_pilot_remarks', PILOT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.classify_loop


def host():
    return {'os': platform.system(), 'release': platform.release(), 'machine': platform.machine(),
            'byte_order': sys.byteorder}


def explicit(bundle, backend, mode, driver, timeout, case, *, save):
    command = None
    if driver['status'] == 'ok':
        command = [driver['path'], backend, mode, str(bundle)]
        status, out, err = keep(bundle if save else None, backend, invoke(command, bundle, timeout))
        if not save:
            if (out != (bundle / f'{backend}.stdout').read_bytes() or
                    err != (bundle / f'{backend}.stderr').read_bytes()):
                raise ValueError(f'identity_drift: {backend} raw observations or diagnostics changed')
        if status['status'] == 'ok':
            try:
                lanes = cases.decode(case, out)
            except ValueError as e:
                status.update(status='incomplete_output', detail=str(e))
            else:
                failure = cases.compare(case, lanes)
                status.update(status='wrong_lanes' if failure else 'match', failure=failure, lanes=lanes)
        elif status['status'] == 'failed':
            error = err.decode(errors='replace')
            status['status'] = next((v for v in DRIVER_STATUSES if error.startswith(f'Error: {v}:')), 'driver_failed')
    else:
        status = {'status': 'unavailable' if driver['status'] == 'unavailable' else 'tool_probe_' + driver['status']}
    covered = dict(Counter(s['op'] for s in case['steps'])) if 'lanes' in status else {}
    return dict(status, operation_counts=covered), command


def compile_native(bundle, clang, timeout, control, locations, source):
    binding = {'cwd': str(bundle), 'source': str(source.resolve()), 'source_sha256': sha(source),
               'target': clang.get('target'), 'locations': locations, 'builds': {}, 'commands': {}}
    if clang['status'] != 'ok':
        binding['status'] = clang['status']
        return binding
    compiler = [clang['path'], f"--target={clang['target']}"]
    common = [*compiler, '-std=c11', '-O3']

    def build(name, command):
        binding['commands'][name] = command
        status, _, _ = keep(bundle, name, invoke(command, bundle, timeout))
        return status['status']

    harness = bundle / 'harness.o'
    status = build('harness-build', [*common, '-fno-vectorize', '-fno-slp-vectorize',
                                    '-c', str(bundle / 'harness.c'), '-o', str(harness)])
    binding['status'] = status
    if status != 'ok':
        return binding
    binding['harness_object_sha256'] = sha(harness)
    for mode in ('optimized', 'scalar'):
        obj, exe, yaml = (bundle / f'{mode}.{ext}' for ext in ('o', 'exe', 'yaml'))
        flags = [] if mode == 'optimized' else ['-fno-vectorize', '-fno-slp-vectorize']
        command = [*common, *flags, '-gline-tables-only', '-fsave-optimization-record=yaml',
                   '-foptimization-record-passes=^loop-vectorize$',
                   f'-foptimization-record-file={yaml}', '-c', str(source), '-o', str(obj)]
        status = build(f'{mode}-compile', command)
        build_info = binding['builds'][mode] = {'status': status}
        if status != 'ok':
            continue
        build_info['object_sha256'] = sha(obj)
        build_info['remarks_sha256'] = sha(yaml) if yaml.is_file() else None
        status = build(f'{mode}-link', [*compiler, str(obj), str(harness), '-o', str(exe)])
        if status != 'ok':
            build_info['status'] = status
            continue
        build_info.update(executable_sha256=sha(exe),
                          fault_arg='1' if mode == 'optimized' and control == 'wrong-tail' else '0')
        binding['commands'][f'{mode}-run'] = [str(exe), build_info['fault_arg']]
    return binding


def native_run(bundle, case, binding, parser, timeout, *, save):
    count, maps = native.project(case)
    if not maps:
        return {'status': 'not-applicable', 'reason': 'no lane-wise steps'}
    data = (bundle / 'native-inputs.bin').read_bytes()
    if native.stream(count, maps) != data:
        raise ValueError('identity_drift: native projection words changed')
    if sha(bundle / 'maps.c') != binding['source_sha256']:
        raise ValueError('identity_drift: native source changed')
    # Classify source locations against the compile-time path, even if the bundle moved.
    results = {}
    for mode in ('optimized', 'scalar'):
        build = binding['builds'].get(mode)
        if not build or build['status'] != 'ok':
            results[mode] = {'status': build['status'] if build else binding['status']}
            continue
        exe = bundle / f'{mode}.exe'
        if (sha(exe) != build['executable_sha256'] or sha(bundle / f'{mode}.o') != build['object_sha256'] or
                sha(bundle / 'harness.o') != binding['harness_object_sha256']):
            raise ValueError(f'identity_drift: stale {mode} build binding')
        record = bundle / f'{mode}.yaml'
        if (sha(record) if record.is_file() else None) != build['remarks_sha256']:
            raise ValueError(f'identity_drift: stale {mode} remark binding')
        run_name = f'{mode}-run'
        result, out, err = keep(bundle if save else None, run_name,
                                invoke([str(exe), build['fault_arg']], bundle, timeout, data))
        if not save and (out != (bundle / f'{run_name}.stdout').read_bytes() or
                         err != (bundle / f'{run_name}.stderr').read_bytes()):
            raise ValueError(f'identity_drift: {mode} native observations changed')
        if result['status'] == 'ok':
            try:
                failure = native.compare(count, maps, out)
            except ValueError as e:
                result.update(status='incomplete_output', detail=str(e))
            else:
                result.update(status='wrong_words' if failure else 'match', failure=failure)
        results[mode] = result
    remarks = native.remark_summary(classifier(parser), bundle, binding, results, binding['locations'])
    return dict(status='compared' if all('failure' in r for r in results.values()) else 'not-compared',
                semantics=results, **remarks)


def artifacts(bundle):
    result = {}
    for path in sorted(bundle.iterdir()):
        if path.is_symlink() or not path.is_file():
            raise ValueError(f'identity_drift: unexpected bundle entry {path.name}')
        if path.name != 'receipt.json':
            result[path.name] = sha(path)
    return result


def selected_mode(control, backend):
    if control == 'wrong-shuffle':
        return control
    if backend == 'wasm' and control in WASM_CONTROLS:
        return control
    return 'emit'


def capture(bundle, case, control, driver, clang, timeout):
    cases.validate(case)
    operations = {step['op'] for step in case['steps']}
    if control == 'wrong-shuffle' and 'shuffle' not in operations:
        raise ValueError('wrong-shuffle requires a shuffle step')
    if control in ('wrong-loop', 'wrong-tail') and not operations.intersection(native.EXPRESSIONS):
        raise ValueError(f'{control} requires a lane-wise step')
    bundle.mkdir()
    (bundle / 'case.json').write_bytes(cases.encode(case))
    (bundle / 'inputs.bin').write_bytes(cases.raw_inputs(case))
    put(bundle / 'oracle.json', cases.evaluate(case))
    tools = {'driver': tool(driver, timeout), 'clang': tool(clang, timeout, clang=True), 'pilot': pilot_identity()}
    results, commands = {}, {}
    for backend in ('clif', 'wasm'):
        results[backend], commands[backend] = explicit(bundle, backend, selected_mode(control, backend),
                                                        tools['driver'], timeout, case, save=True)
    count, maps = native.project(case)
    binding = None
    if maps:
        text, locations = native.source(maps, control)
        source = bundle / 'maps.c'
        source.write_text(text)
        shutil.copyfile(HERE / 'harness.c', bundle / 'harness.c')
        (bundle / 'native-inputs.bin').write_bytes(native.stream(count, maps))
        binding = compile_native(bundle, tools['clang'], timeout, control, locations, source)
    results['native'] = native_run(bundle, case, binding, tools['pilot'], timeout, save=True)
    receipt = {'version': 1, 'control': control, 'host': host(), 'timeout': timeout, 'tools': tools,
               'commands': commands, 'native_binding': binding, 'results': results, 'artifacts': artifacts(bundle)}
    put(bundle / 'receipt.json', receipt)
    return receipt


def replay(bundle, overrides=None):
    manifest = bundle / 'receipt.json'
    if manifest.is_symlink():
        raise ValueError('identity_drift: receipt is not a regular retained file')
    receipt = json.loads(manifest.read_bytes(), object_pairs_hook=cases.unique_fields)
    if receipt['version'] != 1 or receipt['artifacts'] != artifacts(bundle):
        raise ValueError('identity_drift: artifact inventory or digest changed')
    timeout, tools = receipt['timeout'], receipt['tools']
    if receipt['host'] != host():
        raise ValueError('identity_drift: host changed')
    for name in ('driver', 'clang'):
        selected = (overrides or {}).get(name) or tools[name]['requested']
        if tool(selected, timeout, clang=name == 'clang') != tools[name]:
            raise ValueError(f'identity_drift: {name} identity changed')
    if pilot_identity() != tools['pilot']:
        raise ValueError('identity_drift: native remark parser identity changed')
    case = cases.load(bundle / 'case.json')
    if cases.raw_inputs(case) != (bundle / 'inputs.bin').read_bytes():
        raise ValueError('identity_drift: case inputs disagree with retained words')
    if cases.evaluate(case) != json.loads((bundle / 'oracle.json').read_bytes()):
        raise ValueError('identity_drift: oracle words changed')
    results = {}
    for backend in ('clif', 'wasm'):
        recorded = receipt['results'][backend]['status']
        if recorded in ('unsupported_target', 'driver_failed') and (
                not (bundle / ('program.clif' if backend == 'clif' else 'program.wasm')).is_file()
                or backend == 'clif' and not (bundle / 'program.code').is_file()):
            raise ValueError(f'cannot replay {backend}: capture did not retain an executable artifact')
        mode = selected_mode(receipt['control'], backend)
        mode = f'replay-{mode}' if mode in WASM_CONTROLS else 'replay'
        results[backend] = explicit(bundle, backend, mode, tools['driver'], timeout, case, save=False)[0]
    results['native'] = native_run(bundle, case, receipt['native_binding'], tools['pilot'], timeout, save=False)
    if results != receipt['results']:
        raise ValueError('identity_drift: replay verdict changed')
    return receipt


def summary(receipt):
    results = receipt['results']
    return {name: {key: val for key, val in result.items() if key != 'lanes'}
            for name, result in results.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)
    gen = sub.add_parser('generate')
    gen.add_argument('case', type=Path)
    gen.add_argument('--seed', type=lambda s: int(s, 0), default=1)
    gen.add_argument('--size', type=int, default=10)
    gen.add_argument('--rows', type=int, default=4)
    check = sub.add_parser('check')
    check.add_argument('case', type=Path)
    run = sub.add_parser('run')
    run.add_argument('case', type=Path)
    run.add_argument('bundle', type=Path)
    run.add_argument('--driver', default=str(DEFAULT_DRIVER))
    run.add_argument('--clang', default='clang')
    run.add_argument('--timeout', type=float, default=30)
    run.add_argument('--control', choices=CONTROLS, default='none')
    check_replay = sub.add_parser('replay')
    check_replay.add_argument('bundle', type=Path)
    check_replay.add_argument('--driver')
    check_replay.add_argument('--clang')
    shrink = sub.add_parser('reduce')
    shrink.add_argument('original', type=Path)
    shrink.add_argument('reduced', type=Path)
    shrink.add_argument('--backend', required=True, choices=('clif', 'wasm', 'optimized', 'scalar'))
    shrink.add_argument('--attempts', type=int, default=64)
    args = parser.parse_args()
    try:
        if args.action == 'generate':
            encoded = cases.encode(cases.generate(args.seed, args.size, args.rows))
            with args.case.open('xb') as f:
                f.write(encoded)
            return 0
        if args.action == 'check':
            case = cases.load(args.case)
            print(json.dumps({'status': 'valid', 'rows': len(case['inputs']), 'steps': case['size']}))
            return 0
        if args.action == 'run':
            if not 0 < args.timeout <= 600:
                raise ValueError('timeout must be positive and at most 600 seconds')
            case = cases.load(args.case)
            result = capture(args.bundle.resolve(), case, args.control, args.driver, args.clang, args.timeout)
        elif args.action == 'replay':
            result = replay(args.bundle.resolve(), {'driver': args.driver, 'clang': args.clang})
        else:
            from reduce import reduce_bundle
            result = reduce_bundle(args.original.resolve(), args.reduced.resolve(), args.backend, args.attempts)
        print(json.dumps(summary(result), indent=2, sort_keys=True))
        return 0
    except (ValueError, OSError, KeyError, TypeError) as e:
        print(str(e), file=sys.stderr)
        return 2


if __name__ == '__main__':
    # The reducer imports capture and replay from this module.
    sys.modules.setdefault('run', sys.modules[__name__])
    sys.exit(main())

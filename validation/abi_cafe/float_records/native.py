"""Compile layout assertions and the alternate callback callee. Do not run binaries."""

import hashlib
import json
from pathlib import Path
from tempfile import mkdtemp


TARGET = 'aarch64-apple-darwin'


def _digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _input(work, path):
    path = (work / path).resolve()
    path.relative_to(work)
    if not path.is_file() or not path.stat().st_size:
        raise ValueError(f'missing or empty input: {path}')
    return path


def _assertions(language, source, layouts):
    if language == 'cc':
        lines = ['#include <stddef.h>', '#include <float.h>', '#include <limits.h>',
                 '_Static_assert(CHAR_BIT == 8 && sizeof(float) == 4 && FLT_RADIX == 2 && '
                 'FLT_MANT_DIG == 24 && FLT_MIN_EXP == -125 && FLT_MAX_EXP == 128, "binary32");']
    else:
        lines = [f'include!({json.dumps(str(source), ensure_ascii=False)});']
    for record in ('Float4', 'Float5'):
        facts = layouts[record]
        fields = facts['fields']
        if fields != list('abcde'[:int(record[-1])]) or len(fields) != len(facts['offsets']):
            raise ValueError(f'incomplete fields for {record}')
        size, align = facts['size'], facts['align']
        if language == 'cc':
            lines.extend([f'_Static_assert(sizeof({record}) == {size}, "{record} size");',
                          f'_Static_assert(_Alignof({record}) == {align}, "{record} alignment");'])
        else:
            lines.extend([f'const _: () = assert!(core::mem::size_of::<{record}>() == {size});',
                          f'const _: () = assert!(core::mem::align_of::<{record}>() == {align});'])
        for field, offset in zip(fields, facts['offsets']):
            if language == 'cc':
                lines.extend([f'_Static_assert(offsetof({record}, {field}) == {offset}, "{record}.{field} offset");',
                              f'_Static_assert(_Generic((({record}*)0)->{field}, float: 1, default: 0), "{record}.{field} type");'])
            else:
                lines.extend([f'const _: () = assert!(core::mem::offset_of!({record}, {field}) == {offset});',
                              f'const _: fn(&{record}) -> &f32 = |v| &v.{field};'])
    return '\n'.join(lines) + '\n'


def check_layouts(manifest, sources, work, cc, rustc, command):
    probes = {}
    layouts = manifest.get('layouts', {})
    for lang in ('cc', 'rustc'):
        for role in ('caller', 'callee'):
            label = f'layout-{lang}-{role}'
            probe = probes[label] = {'status': 'incomplete'}
            try:
                if manifest['target'] != TARGET:
                    raise ValueError('unexpected target')
                source = _input(work, sources[lang, role])
                root = Path(mkdtemp(prefix=label + '-', dir=work))
                ext = 'c' if lang == 'cc' else 'rs'
                assertions = root / ('layout.' + ext)
                assertions.write_text(_assertions(lang, source, layouts), encoding='utf-8')
                probe.update(assertions=str(assertions.relative_to(work)), assertions_sha256=_digest(assertions),
                             source=str(source.relative_to(work)), source_sha256=_digest(source))
                if lang == 'cc':
                    out = root / 'layout.o'
                    argv = [cc, '-target', TARGET, '-std=c11', '-include', source, '-c', assertions]
                else:
                    out = root / 'layout.rmeta'
                    argv = [rustc, '--target', TARGET, '--crate-type=lib', '--emit=metadata', assertions]
                result = command(label, list(map(str, [*argv, '-o', out])))
                if result['exit'] != 0:
                    probe['status'] = 'compile-failure'
                elif out.is_file() and out.stat().st_size:
                    probe['status'] = 'pass'
                else:
                    probe['reason'] = 'missing compiler output'
            except (KeyError, OSError, TypeError, ValueError) as exc:
                probe['reason'] = str(exc)
    return {'status': 'pass' if all(p['status'] == 'pass' for p in probes.values()) else 'failure',
            'expected': layouts, 'field_type': 'binary32', 'probes': probes}


def build_swap(test, work, cc, rustc, manifest, command):
    evidence = {'status': 'incomplete'}
    try:
        if manifest['target'] != TARGET:
            raise ValueError('unexpected target')
        results = test['results']
        source = _input(work, results['source']['Ok']['callee_src'])
        temp = _input(work, results['link']['Ok']['test_bin']).parent
        harness = _input(work, temp / 'harness_main.rs')
        name = Path(results['build']['Ok']['caller_lib'])
        # ABI Cafe reports a linker name. Some reports contain the archive path.
        archive = _input(work, name if name.suffix == '.a' else temp / f'lib{name}.a')
        root = Path(mkdtemp(prefix='swap-', dir=work))
        fixture = root / 'swap.c'
        fixture.write_bytes(Path(__file__).with_name('swap.c').read_bytes())
        obj, binary = root / 'swap.o', root / 'swap'
        evidence['inputs'] = {str(p.relative_to(work)): _digest(p) for p in (source, harness, archive, fixture)}
        for label, failure, output, argv in [
            ('swap-compile', 'build-failure', obj,
             [cc, '-target', TARGET, '-std=c11', '-Dcarry5=abi_original_carry5', '-include', source, '-c', fixture, '-o', obj]),
            ('swap-link', 'link-failure', binary,
             [rustc, '--target', TARGET, '--crate-type=bin', harness, '-C', f'link-arg={archive}', '-C', f'link-arg={obj}', '-o', binary]),
        ]:
            result = command(label, list(map(str, argv)))
            if result['exit'] != 0 or not output.is_file() or not output.stat().st_size:
                evidence.update(status=failure, command=label, exit=result['exit'])
                return evidence, None
            evidence[str(output.relative_to(work))] = _digest(output)
        evidence['status'] = 'built'
        return evidence, binary
    except (KeyError, OSError, TypeError, ValueError) as exc:
        evidence['reason'] = str(exc)
        return evidence, None

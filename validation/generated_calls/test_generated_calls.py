import json
from pathlib import Path
import struct
import tempfile
import unittest

from emit import kdl, probe
from evidence import edges, pressure
from graph import generate, interpret, validate
from run import check_report, frozen, inventory, replay, rows


class GraphTests(unittest.TestCase):
    def test_fixed_corpus(self):
        arities = set()
        for seed in (2026, 2027):
            case = generate(seed)
            saved = json.loads(json.dumps(case))
            self.assertEqual(case, generate(seed))
            self.assertEqual(interpret(case), interpret(saved))
            shape = frozen(saved)
            arities.update(len(s['params']) for s in shape['signatures'])
            self.assertIn('v6 "Pair"', kdl(saved))
            target = len(case['nodes']) - 1
            leaf_visits = [e for e in interpret(case)[0]['edges'] if e['edge'][2] == target]
            self.assertEqual(len(leaf_visits), 1 + seed % 2)
        self.assertEqual(arities, {0, 1, 7, 8, 9, 12})

    def test_invalid_edges_and_budgets(self):
        case = generate(2026)
        case['nodes'][1]['calls'][0]['args'].pop()
        with self.assertRaisesRegex(ValueError, 'edge 1:0: arity'):
            validate(case)
        case['nodes'][1]['calls'][0]['target'] = 0
        with self.assertRaisesRegex(ValueError, 'edge 1:0: target'):
            validate(case)
        case = generate(2027)
        case['inputs'] *= 33
        with self.assertRaisesRegex(ValueError, 'inputs'):
            validate(case)
        case = generate(2027)
        result = case['nodes'][0]['result']
        for _ in range(10):
            result[1] = ['xor', result[1], ['const', 0]]
        with self.assertRaisesRegex(ValueError, 'operation budget'):
            validate(case)

    def test_position_controls(self):
        for seed in (2026, 2027):
            case = generate(seed)
            expected = interpret(case)[0]['fields']
            control = json.loads(json.dumps(case))
            args = control['nodes'][1]['calls'][0]['args']
            args[7], args[8] = args[8], args[7]
            self.assertNotEqual(interpret(control)[0]['fields'], expected)
            control = json.loads(json.dumps(case))
            target = control['nodes'][1]['calls'][0]['target']
            result = control['nodes'][target]['result']
            result[1], result[2] = result[2], result[1]
            self.assertNotEqual(interpret(control)[0]['fields'], expected)


def macho(path, start, symbols, words, relocations=()):
    """Write a small arm64 Mach-O fixture with text, symbols, and optional relocations."""
    offset = 32 + 152 + 24
    code = struct.pack(f'<{len(words)}I', *words)
    relocs = b''.join(struct.pack('<II', address, 0x2d000000 | symbol) for address, symbol in relocations)
    symoff = offset + len(code) + len(relocs)
    names = b'\0'
    entries = b''
    for name, address in symbols:
        entries += struct.pack('<IBBHQ', len(names), 0x0f if address is not None else 1,
                               int(address is not None), 0, address or 0)
        names += name.encode() + b'\0'
    header = struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, 1, 2, 176, 0, 0)
    segment = struct.pack('<II16s4Q4I', 0x19, 152, b'__TEXT', 0, 0, 0, 0, 0, 0, 1, 0)
    section = struct.pack('<16s16sQQ8I', b'__text', b'__TEXT', start, len(code), offset, 2,
                          offset + len(code), len(relocations), 0, 0, 0, 0)
    table = struct.pack('<6I', 2, 24, symoff, len(symbols), symoff + len(entries), len(names))
    path.write_bytes(header + segment + section + table + code + relocs + entries + names)


class EvidenceTests(unittest.TestCase):
    def test_missing_or_nonreturning_edge(self):
        case = {'nodes': [{'calls': [{'target': 1}]}, {'calls': []}]}
        ret = 0xd65f03c0
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            macho(base / 'gc0.o', 0, [('_gc0', 0), ('_gc1', None)], [0x94000000, ret], [(0, 1)])
            macho(base / 'gc1.o', 0, [('_gc1', 0)], [ret])
            binary = base / 'graph'
            symbols = [('_gc0', 0x1000), ('_gc1', 0x1008)]
            macho(binary, 0x1000, symbols, [0x94000002, ret, ret])
            self.assertEqual(edges(case, base)[0]['linked_target'], 0x1008)
            macho(binary, 0x1000, symbols, [0x14000002, ret, ret])
            with self.assertRaisesRegex(ValueError, 'linked BL'):
                edges(case, base)
            macho(base / 'gc0.o', 0, [('_gc0', 0), ('_gc1', None)], [0x94000000, ret])
            with self.assertRaisesRegex(ValueError, 'call relocation'):
                edges(case, base)

    def test_pressure_rejects_spill_only(self):
        start, end, call = 0x1000, 0x1020, 0x1008
        code = '''00001000 stp x19, x20, [sp, #16]
00001004 mov x19, x0
00001008 bl 0x2000
0000100c eor x0, x0, x19
00001010 ldp x19, x20, [sp, #16]
00001014 ret
'''
        self.assertEqual(pressure(code, start, end, call)['live'][0]['register'], 'x19')
        spill_only = code.replace('mov x19, x0', 'str x0, [sp]').replace('eor x0, x0, x19', 'ldr x0, [sp]')
        with self.assertRaisesRegex(ValueError, 'pressure evidence'):
            pressure(spill_only, start, end, call)
        self.assertIn('bl _tag_control', probe('clear-x19'))
        self.assertIn('mov x19, #0', probe('clear-x19'))
        self.assertNotIn('mov x19, #0\n', probe('clean'))

    def test_missing_function_result(self):
        manifest = frozen(generate(2026))['manifest']
        options = dict(convention='C', repr='C', val_generator='Graffiti',
                       val_writer='HarnessCallback', functions='All')
        tests = []
        for pair in manifest['pairs']:
            caller, callee = pair.split('_calls_')
            key = dict(caller=caller, callee=callee, test='generated', options=options)
            check = dict(subtest_names=[f'generated::conv_c::repr_c::{pair}::{f}' for f in manifest['functions']],
                         subtest_checks=[{'result': {'Ok': None}} for _ in manifest['functions']], all_passed=True)
            tests.append(dict(key=key, results=dict(ran_to='check', check=check), conclusion='Passed'))
        report = dict(tests=tests, summary=dict(num_tests=2, num_passed=2, num_failed=0, num_busted=0, num_skipped=0))
        check = tests[1]['results']['check']
        check['subtest_names'].pop()
        check['subtest_checks'].pop()
        verdict = check_report(report, manifest)
        self.assertEqual(verdict['status'], 'incomplete')
        self.assertEqual(verdict['function'], 'gc4')

    def test_missing_run_and_changed_object(self):
        self.assertEqual(rows('1 2 3 1\n', 1), [[1, 2, 3, 1]])
        with self.assertRaisesRegex(ValueError, 'execution rows'):
            rows('', 1)
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            obj = base / 'gc0.o'
            obj.write_bytes(b'original')
            (base / 'identity.json').write_text(json.dumps(inventory(base)))
            obj.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'artifact identity changed'):
                replay(base)


if __name__ == '__main__':
    unittest.main()

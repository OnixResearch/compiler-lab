"""Check named function extents in real x86-64 ELF objects."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from validation.llvm_pipelines.function_extent import measure_object
from validation.llvm_pipelines.run import compare_extent


PROFILE = hashlib.sha256(b'x86_64-pc-linux-gnu test profile').hexdigest()


def assembly(body='movl $1, %eax\nretq', size='.size entry, .-entry', data_bytes=4):
    return f"""
.text
.type before,@function
before:
    retq
.size before, .-before
.fill 7, 1, 0x90
.globl entry
.type entry,@function
entry:
    {body}
{size}
.type after,@function
after:
    retq
.size after, .-after
.section .rodata,"a",@progbits
.fill {data_bytes}, 1, 0x55
"""


class FunctionBytesTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        search = os.environ.get('LLVM_BINDIR')
        cls.mc = shutil.which('llvm-mc', path=search)
        cls.readobj = shutil.which('llvm-readobj', path=search)
        if not cls.mc or not cls.readobj:
            raise unittest.SkipTest('llvm-mc and llvm-readobj must be in LLVM_BINDIR or on PATH')

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def assemble(self, source, name='fixture'):
        obj = self.root / f'{name}.o'
        subprocess.run(
            [self.mc, '-triple=x86_64-pc-linux-gnu', '-filetype=obj', '-o', obj, '-'],
            input=source, text=True, check=True, cwd=self.root, timeout=10,
        )
        return obj

    def measure(self, obj, entry='entry'):
        row = measure_object(obj, entry, self.readobj, 10)
        data = obj.read_bytes()
        self.assertEqual(row['entry'], entry)
        self.assertEqual(row['object_bytes'], len(data))
        self.assertEqual(row['object_sha256'], hashlib.sha256(data).hexdigest())
        return dict(row, profile_sha256=PROFILE)

    # r[verify function_bytes.bound_extent]
    def test_exact_function_with_neighbors_and_padding(self):
        obj = self.assemble(assembly())
        row = self.measure(obj)
        self.assertEqual(row['status'], 'measured', row)
        section = row['section']
        self.assertEqual(section['name'], '.text')
        self.assertEqual(section['bytes'], 15)
        code = bytes.fromhex('b8 01 00 00 00 c3')
        offset = section['file_offset'] + 8
        self.assertEqual(obj.read_bytes()[offset:offset + len(code)], code)
        function = row['function']
        self.assertEqual(function['offset'], 8)
        self.assertEqual(function['bytes'], len(code))
        self.assertEqual(function['sha256'], hashlib.sha256(code).hexdigest())
        self.assertEqual(row['relocations'], [])

    def test_unavailable_extents_retain_object_facts(self):
        cases = [
            ('absent_symbol', 'absent', '.size entry, .-entry'),
            ('missing_size', 'entry', ''),
            ('zero_size', 'entry', '.size entry, 0'),
            # Nine bytes fit in the section but not after the eight-byte prefix.
            ('past_section_end', 'entry', '.size entry, 9'),
        ]
        for name, entry, size in cases:
            with self.subTest(name=name):
                row = self.measure(self.assemble(assembly(size=size), name), entry)
                self.assertEqual(row['status'], 'unavailable', row)
                self.assertTrue(row['detail'])
                self.assertNotIn('function', row)

    def test_relocations_use_section_identity_and_half_open_extent(self):
        source = assembly(body='callq callee\nretq').replace('after:\n', 'after:\n.long at_end\n')
        source += '\n.data\n.zero 9\n.long unrelated\n'
        row = self.measure(self.assemble(source))
        self.assertEqual(row['status'], 'measured', row)
        # The call operand starts at offset 9. The next relocation starts at 14.
        # The data relocation also starts at 9, but it belongs to another section.
        self.assertEqual([(r['offset'], r['symbol']) for r in row['relocations']], [(9, 'callee')])
        reloc = row['relocations'][0]
        self.assertEqual(reloc['type'], 'R_X86_64_PLT32')

    # r[verify function_bytes.comparison]
    def test_non_code_growth_and_equal_size_code_change(self):
        base = self.measure(self.assemble(assembly(), 'base'))
        larger = self.measure(self.assemble(assembly(data_bytes=1028), 'larger'))
        changed = self.measure(self.assemble(assembly(body='movl $2, %eax\nretq'), 'changed'))
        self.assertGreater(larger['object_bytes'], base['object_bytes'])
        for candidate, same_object_size, same_hash in ((larger, False, True), (changed, True, False)):
            with self.subTest(same_hash=same_hash):
                self.assertEqual(base['function']['bytes'], candidate['function']['bytes'])
                self.assertEqual(base['function']['sha256'] == candidate['function']['sha256'], same_hash)
                comparison = compare_extent(base, candidate)
                self.assertEqual(comparison['status'], 'compared', comparison)
                self.assertIs(comparison['same_object_size'], same_object_size)
                self.assertIs(comparison['same_section_size'], True)
                self.assertIs(comparison['same_function_size'], True)
                self.assertIs(comparison['same_function_sha256'], same_hash)

    def test_refuse_other_entry_profile_or_unavailable_extent(self):
        obj = self.assemble(assembly())
        base = self.measure(obj)
        other_profile = hashlib.sha256(b'other code generator settings').hexdigest()
        for candidate in (self.measure(obj, 'before'), dict(base, profile_sha256=other_profile),
                          self.measure(obj, 'absent')):
            with self.subTest(entry=candidate['entry'], profile=candidate['profile_sha256']):
                comparison = compare_extent(base, candidate)
                self.assertEqual(comparison['status'], 'unavailable', comparison)
                self.assertFalse(any(key.startswith('same_') for key in comparison))

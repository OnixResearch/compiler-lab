"""C, Rust, KDL, and Darwin probe source for a validated case."""
from graph import validate

FIELDS = 'abc'


def ctype(t):
    return 'uint64_t' if t == 'u64' else t


def signature(i, node, rust=False):
    if rust:
        args = ', '.join(f'v{j}: {t}' for j, t in enumerate(node['params']))
        return f'fn gc{i}({args}) -> {node["ret"]}'
    args = ', '.join(f'{ctype(t)} v{j}' for j, t in enumerate(node['params'])) or 'void'
    return f'{ctype(node["ret"])} gc{i}({args})'


HEADER = '''#include <stdint.h>
#include <stddef.h>
typedef struct { uint64_t a, b; } Pair;
typedef struct { uint64_t a, b, c; } Triple;
_Static_assert(sizeof(Pair)==16 && _Alignof(Pair)==8 && offsetof(Pair,a)==0 && offsetof(Pair,b)==8, "Pair layout");
_Static_assert(sizeof(Triple)==24 && _Alignof(Triple)==8 && offsetof(Triple,a)==0 && offsetof(Triple,b)==8 && offsetof(Triple,c)==16, "Triple layout");
static inline uint64_t rotl64(uint64_t value, uint32_t shift) {
    uint32_t amount = shift & 63u;
    if (amount == 0u) return value;
    return (value << amount) | (value >> (64u - amount));
}
'''
RUST = '''#![no_std]
#![allow(dead_code, unused_variables)]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Pair { a: u64, b: u64 }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Triple { a: u64, b: u64, c: u64 }
const _: () = {
    use core::mem::{size_of, align_of, offset_of};
    assert!(size_of::<Pair>() == 16 && align_of::<Pair>() == 8 && offset_of!(Pair,a) == 0 && offset_of!(Pair,b) == 8);
    assert!(size_of::<Triple>() == 24 && align_of::<Triple>() == 8 && offset_of!(Triple,a) == 0 && offset_of!(Triple,b) == 8 && offset_of!(Triple,c) == 16);
};
'''


def expression(e, rust):
    op, *args = e
    if op == 'const':
        return f'{args[0]}u64' if rust else f'UINT64_C({args[0]})'
    if op == 'ref':
        return f'v{args[0]}'
    if op == 'field':
        return f'v{args[0]}.{FIELDS[args[1]]}'
    args = [expression(a, rust) for a in args]
    if op in ('Pair', 'Triple'):
        if rust:
            return op + ' { ' + ', '.join(f'{f}: {a}' for f, a in zip(FIELDS, args)) + ' }'
        return f'({op}){{' + ', '.join(args) + '}'
    a, b = args
    if op == 'add':
        return f'({a}).wrapping_add({b})' if rust else f'({a} + {b})'
    if op == 'xor':
        return f'({a} ^ {b})'
    return f'({a}).rotate_left((({b}) & 63) as u32)' if rust else f'rotl64({a}, (uint32_t)({b}))'


def unit(case, i, rust, control):
    nodes = case['nodes']
    node = nodes[i]
    targets = sorted({c['target'] for c in node['calls']})
    lines = [RUST if rust else HEADER]
    if rust and targets:
        lines.append('extern "C" {')
    lines.extend(signature(t, nodes[t], rust) + ';' for t in targets)
    if rust and targets:
        lines.append('}')
    if rust:
        lines.append('#[no_mangle]\npub extern "C" ' + signature(i, node, True) + ' {')
    else:
        lines.append(signature(i, node) + ' {')
    for j, call in enumerate(node['calls'], len(node['params'])):
        t = call['target']
        args = [expression(a, rust) for a in call['args']]
        if control == 'swap-args' and i == 1 and len(args) == 9:
            args[7], args[8] = args[8], args[7]
        decl = 'let' if rust else ctype(nodes[t]['ret'])
        invoke = f'gc{t}(' + ', '.join(args) + ')'
        lines.append(f'    {decl} v{j} = ' + (f'unsafe {{ {invoke} }}' if rust else invoke) + ';')
    result = node['result']
    if control == 'swap-fields' and len(node['params']) == 9:
        tag, a, b, c = result
        result = [tag, b, a, c]
    lines.append('    ' + ('return ' if not rust else '') + expression(result, rust) + (';' if not rust else ''))
    return '\n'.join([*lines, '}', ''])


def kdl(case):
    validate(case)
    lines = ['struct "Pair" {\n    a "u64"\n    b "u64"\n}',
             'struct "Triple" {\n    a "u64"\n    b "u64"\n    c "u64"\n}']
    for i, node in enumerate(case['nodes']):
        lines.append(f'fn "gc{i}" {{')
        if node['params']:
            lines.append('    inputs {')
            lines.extend(f'        v{j} "{t}"' for j, t in enumerate(node['params']))
            lines.append('    }')
        lines.extend(['    outputs {', f'        _ "{node["ret"]}"', '    }', '}'])
    return '\n'.join(lines) + '\n'


DRIVER = HEADER + '''#include <stdio.h>
#include <inttypes.h>
extern unsigned probe(const uint64_t *, Triple *);
int main(void) {
    uint64_t v[12];
    while (scanf("%" SCNu64, &v[0]) == 1) {
        for (int i=1; i<12; ++i) if (scanf("%" SCNu64, &v[i]) != 1) return 2;
        Triple out;
        unsigned tags = probe(v, &out);
        printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " %u\\n", out.a, out.b, out.c, tags);
    }
    return feof(stdin) ? 0 : 2;
}
'''


def probe(control):
    # Frame: outgoing stack arguments, saved tags, frame pointer and link register.
    lines = ['.text', '.p2align 2', '.globl _probe', '_probe:', 'sub sp, sp, #128',
             'stp x29, x30, [sp, #112]', 'add x29, sp, #112', 'mov x9, x0', 'mov x8, x1']
    for r in range(19, 29, 2):
        lines.append(f'stp x{r}, x{r+1}, [sp, #{32 + 8*(r-19)}]')
    for r in range(19, 29):
        lines.append(f'mov x{r}, #{0x5100+r}')
    for i in range(0, 8, 2):
        lines.append(f'ldp x{i}, x{i+1}, [x9, #{8*i}]')
    lines += ['ldp x10, x11, [x9, #64]', 'ldp x12, x13, [x9, #80]',
              'stp x10, x11, [sp]', 'stp x12, x13, [sp, #16]',
              'bl _tag_control' if control == 'clear-x19' else 'bl _gc0', 'mov w0, #0']
    for r in range(19, 29):
        lines += [f'mov x9, #{0x5100+r}', f'cmp x{r}, x9', 'cset w9, ne', f'orr w0, w0, w9, lsl #{r-19}']
    for r in range(19, 29, 2):
        lines.append(f'ldp x{r}, x{r+1}, [sp, #{32 + 8*(r-19)}]')
    lines += ['ldp x29, x30, [sp, #112]', 'add sp, sp, #128', 'ret']
    if control == 'clear-x19':
        # Preserve stack arguments and the hidden result pointer when forwarding.
        lines += ['_tag_control:', 'ldp x9, x10, [sp]', 'ldp x11, x12, [sp, #16]',
                  'sub sp, sp, #48', 'stp x29, x30, [sp, #32]', 'add x29, sp, #32',
                  'stp x9, x10, [sp]', 'stp x11, x12, [sp, #16]', 'bl _gc0',
                  'ldp x29, x30, [sp, #32]', 'add sp, sp, #48', 'mov x19, #0', 'ret']
    return '\n'.join(lines) + '\n'

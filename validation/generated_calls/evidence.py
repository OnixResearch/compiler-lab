"""Bind arm64 Mach-O branch relocations to returning linked calls."""
import re
import struct

from graph import require


class MachO:
    def __init__(self, path):
        data = path.read_bytes()

        def unpack(fmt, at):
            return struct.unpack_from('<' + fmt, data, at)

        magic, cpu, _, _, ncmds = unpack('5I', 0)
        require(magic == 0xfeedfacf and cpu == 0x100000c, f'{path}: not arm64 Mach-O')
        pos = 32
        text = symtab = None
        section_index = 0
        for _ in range(ncmds):
            cmd, size = unpack('2I', pos)
            require(size >= 8 and pos + size <= len(data), 'Mach-O load command size')
            if cmd == 0x19:
                count, = unpack('I', pos + 64)
                for i in range(count):
                    section_index += 1
                    at = pos + 72 + i * 80
                    if data[at:at+16].rstrip(b'\0') == b'__text':
                        text = (section_index, *unpack('QQ4I', at+32))
            if cmd == 2:
                symtab = unpack('4I', pos+8)
            pos += size
        require(text is not None and symtab is not None, f'{path}: missing text or symbols')
        index, self.start, length, offset, _, reloc, nreloc = text
        self.code = data[offset:offset+length]
        require(len(self.code) == length and length % 4 == 0, 'invalid text size')
        symoff, count, strings, stringsize = symtab
        names = data[strings:strings+stringsize]
        self.symbols = {}
        symbol_names = []
        for i in range(count):
            name, kind, sec, _, value = unpack('IBBHQ', symoff + i*16)
            end = names.find(b'\0', name)
            require(end >= name, 'invalid Mach-O symbol name')
            name = names[name:end].decode(errors='replace')
            symbol_names.append(name)
            if kind & 0x0e == 0x0e and sec == index and not kind & 0xe0:
                self.symbols[name] = value
        self.relocations = []
        for i in range(nreloc):
            addr, info = unpack('2I', reloc + i*8)
            if info >> 28 == 2:  # ARM64_RELOC_BRANCH26
                symbol = info & 0xffffff
                require((info >> 24) & 15 == 13 and symbol < count, 'invalid branch relocation')
                self.relocations.append((self.start + addr, symbol_names[symbol]))

    def word(self, address):
        offset = address - self.start
        require(0 <= offset <= len(self.code)-4 and offset % 4 == 0, 'call address outside text')
        return struct.unpack_from('<I', self.code, offset)[0]

    def calls(self, symbol):
        require(symbol in self.symbols, f'missing linked symbol {symbol}')
        start = self.symbols[symbol]
        end = min((v for s, v in self.symbols.items() if s.startswith(('_gc', '_probe', '_tag_control', '_main'))
                   and v > start), default=self.start + len(self.code))
        for addr in range(start, end, 4):
            bits = self.word(addr)
            if bits >> 26 == 0b100101:
                delta = bits & 0x3ffffff
                yield addr, addr + 4 * (delta if delta < 1 << 25 else delta - (1 << 26))


def edges(case, directory):
    linked = MachO(directory / 'graph')
    witnesses = []
    for i, node in enumerate(case['nodes']):
        caller = f'_gc{i}'
        targets = [f'_gc{c["target"]}' for c in node['calls']]
        obj = MachO(directory / f'gc{i}.o')
        require(caller in obj.symbols, f'{caller}: missing object definition')
        relocs = sorted((a, s) for a, s in obj.relocations if s.startswith('_gc'))
        require([s for _, s in relocs] == targets, f'{caller}: missing or reordered call relocation')
        inverse = {v: s for s, v in linked.symbols.items() if s.startswith('_gc')}
        calls = [(a, inverse[t]) for a, t in linked.calls(caller) if t in inverse]
        require([s for _, s in calls] == targets, f'{caller}: missing or reordered linked BL')
        for j, ((address, target), (site, _)) in enumerate(zip(relocs, calls, strict=True)):
            require(obj.word(address) >> 26 == 0b100101, f'{caller}:{j}: object call does not return')
            require(address - obj.symbols[caller] == site - linked.symbols[caller], f'{caller}:{j}: call offset changed')
            witnesses.append(dict(caller=caller, ordinal=j, target=target, relocation=address, linked_bl=site,
                                  linked_target=linked.symbols[target]))
    return witnesses


REGISTER = re.compile(r'\b[wx](\d+)\b')
INSTRUCTION = re.compile(r'^\s*([0-9a-fA-F]{8,16})\s+([a-z][a-z0-9.]*)\s*(.*?)\s*$')
# Restrict register witnesses to instructions for which destination and sources are explicit.
ARITH = set('mov add sub eor and orr ror extr lsl lsr madd mul bic ubfx ldr ldur ldp'.split())


def pressure(disassembly, first, end, site):
    parsed = (match.groups() for match in map(INSTRUCTION.match, disassembly.splitlines()) if match)
    ins = [(int(a, 16), op, args.split(';', 1)[0]) for a, op, args in parsed
           if first <= int(a, 16) < end]
    before = {}
    spills = []
    after = False
    live = []
    for address, op, args in ins:
        if address == site:
            require(op == 'bl', 'pressure call not found in disassembly')
            after = True
            continue
        if op in ('str', 'stur', 'stp', 'ldr', 'ldur', 'ldp') and re.search(r'\[(?:sp|x29)\b', args):
            spills.append(dict(address=address, instruction=f'{op} {args}'))
        if not after and (op.startswith('b') and op != 'bic' or op in ('ret', 'cbz', 'cbnz', 'tbz', 'tbnz')):
            before.clear()
        if after and (op.startswith('b') and op != 'bic' or op in ('ret', 'cbz', 'cbnz', 'tbz', 'tbnz')):
            break
        regs = [int(r) for r in REGISTER.findall(args)]
        if op in ARITH and regs:
            count = 2 if op == 'ldp' else 1
            dst, src = regs[:count], regs[count:]
            if after:
                for r in dict.fromkeys(src):
                    if r in before:
                        live.append(dict(register=f'x{r}', write=before.pop(r), read=address,
                                         read_instruction=f'{op} {args}'))
                for r in dst:
                    before.pop(r, None)
            else:
                for r in dst:
                    if 19 <= r <= 28:
                        before.pop(r, None)
                        # The hidden return pointer and frame addresses are not input words.
                        if 8 not in src and (op.startswith('ld') or not re.search(r'\b(?:sp|x29)\b', args)):
                            before[r] = dict(address=address, instruction=f'{op} {args}')
        else:
            # An unknown instruction cannot supply a witness or preserve a candidate.
            for r in regs:
                before.pop(r, None)
    require(after and live, 'missing live preserved-register pressure evidence')
    return dict(call=site, live=live, stack_accesses=spills)

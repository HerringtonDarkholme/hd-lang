#!/usr/bin/env python3
"""objcmp.py QBE FILE.ssa.. : check `qbe -c` against the assembler.

Both write an object from the same IL.  The two may choose another
length for a jump next to an alignment, so padding is left out, and a
jump's target is compared by the number of the instruction it names, and
the address of a jump table by the number of the table.
The assembler resolves a call of a local function, and QBE leaves it to
the linker, so those are left out as well, and so are the sections for a
debugger, which QBE's own objects lack.  A jump to the section of cold
code has a relocation, and counts as a jump to the instruction there.
"""
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

BRANCH = re.compile(r'^(j\w+|call)\s+([0-9a-f]+)(?: <.*>)?$')
NOP = re.compile(r'nop[lw]? |nop$|int3$|^xchg\s+%ax,%ax$')
LEA = re.compile(r'^ *([0-9a-f]+):\tlea +0x[0-9a-f]+\(%rip\),%\w+ +# ([0-9a-f]+)')
RELOC = re.compile(r'^([0-9a-f]{16})\s+([0-9a-f]+)\s+(R_\w+)\s+(?:([0-9a-f]{16})\s+)?(.*)$')


def run(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout


def instructions(obj):
    """The instructions with their places, and the number of the one at
    each place, which is a section and an address.  The jump tables at the
    end of a function are left out: they are no instructions."""
    ins, at, sec, table = [], {}, None, False
    lines = run('objdump', '-dwz', '--no-show-raw-insn', obj).splitlines()
    rels = relocations(obj)
    tables = set()
    for line in lines:
        if line.startswith('Disassembly'):
            sec = line.split()[-1].rstrip(':')
        m = LEA.match(line)
        if m:
            to = int(m[2], 16)
            name = rels.get((sec, int(m[1], 16) + 3), (0, (sec, to - 4)))[1]
            if name[0] == '.text':
                tables.add((name[0], name[1] + 4))
    order = {table: n for n, table in enumerate(sorted(tables))}
    for line in lines:
        part = line.split('\t')
        if len(part) < 2:
            if line.startswith('Disassembly'):
                sec = line.split()[-1].rstrip(':')
            elif line.endswith('>:') and not line.endswith(f'<{sec}>:'):
                ins.append((None, line.split(' ', 1)[1]))
                table = False
            continue
        place = sec, int(part[0].strip(' :'), 16)
        table |= place in tables
        if table:
            continue
        at[place] = len(ins)
        text = re.sub(r'\s*#.*| +$', '', part[1])
        m = LEA.match(line)
        if m and (sec, int(m[2], 16)) in order:
            # padding lies between the two
            text = re.sub(r'0x[0-9a-f]+', f"table {order[sec, int(m[2], 16)]}", text)
        if not NOP.search(text):
            ins.append((place, text))
    return ins, at


def relocations(obj):
    """Where each relocation is, and what it names: a symbol, or a
    place when the object defines it."""
    out = {}
    names, defined, sec = {}, {}, None
    for line in run('readelf', '-SW', obj).splitlines():
        m = re.match(r'^ +\[ *(\d+)\] (\S+)', line)
        if m:
            names[m[1]] = m[2]
    for line in run('readelf', '-sW', obj).splitlines():
        part = line.split()
        if len(part) in (7, 8) and part[6] in names:
            defined[int(part[0][:-1])] = names.get(part[6])
    for line in run('readelf', '-rW', obj).splitlines():
        if line.startswith('Relocation'):
            sec = line.split("'")[1].removeprefix('.rela')
        m = RELOC.match(line)
        if not m:
            continue
        name, sign, add = re.match(r'^(.*?)(?: ([+-]) ([0-9a-f]+))?$', m[5]).groups()
        add = int(add or '0', 16) * (-1 if sign == '-' else 1)
        symbol = int(m[2], 16) >> 32
        if symbol in defined:
            name, add = (defined[symbol], int(m[4] or '0', 16) + add), 0
        if not sec.startswith('.debug_'):
            out[sec, int(m[1], 16)] = (m[3], name, add)
    return out


def normal(obj):
    ins, at = instructions(obj)
    rels = relocations(obj)
    text = []
    for n, (place, s) in enumerate(ins):
        m = BRANCH.match(s)
        if m:
            sec, addr = place
            to = sec, int(m[2], 16)
            # one to the other section
            for k in (1, 2):
                rel = rels.get((sec, addr + k))
                if rel and not isinstance(rel[1], str):
                    del rels[sec, addr + k]
                    to = rel[1][0], rel[1][1] + 4
            if any((sec, addr + k) in rels for k in (1, 2)):
                s = m[1]
            elif to in at:
                s = f'{m[1]} {at[to] - n:+d}'
        text.append(s)
    head = run('objdump', '-h', obj)
    data = []
    for s in ('.rodata', '.data'):
        if re.search(rf' \{s} +(?!0{{8}}| )', head):
            data += [s] + run('objdump', '-s', '-j', s, obj).splitlines()[3:]
    return [text, [(k[0], v) for k, v in sorted(rels.items())], data]


def check(qbe, path):
    with tempfile.TemporaryDirectory() as d:
        try:
            run(qbe, '-o', f'{d}/t.s', path)
            run('as', '--no-warn', '-o', f'{d}/t.o', f'{d}/t.s')
            run(qbe, '-c', '-o', f'{d}/o.o', path)
        except subprocess.CalledProcessError as e:
            return f'{path}: {e.stderr.strip()[:200]}'
        want, got = normal(f'{d}/t.o'), normal(f'{d}/o.o')
    for w, g in zip(want, got):
        for n, (a, b) in enumerate(zip(w, g)):
            if a != b:
                return f'{path}: item {n} is {b}, the assembler has {a}'
        if len(w) != len(g):
            return f'{path}: {len(g)} items, the assembler has {len(w)}'
    return None


def main():
    qbe, files = sys.argv[1], sys.argv[2:]
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        bad = [r for r in pool.map(lambda f: check(qbe, f), files) if r]
    print('\n'.join(bad) if bad else f'{len(files)} files are the same')
    sys.exit(bool(bad))


if __name__ == '__main__':
    main()

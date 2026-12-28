#!/usr/bin/env python3
"""objcmp.py QBE FILE.ssa.. : check `qbe -c` against the assembler.

Both write an object from the same IL.  The two may choose another
length for a jump next to an alignment, so padding is left out, and a
jump's target is compared by the number of the instruction it names.
The assembler resolves a call of a local function, and QBE leaves it to
the linker, so those are left out as well.
"""
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

BRANCH = re.compile(r'^(j\w+|call)\s+([0-9a-f]+)(?: <.*>)?$')
NOP = re.compile(r'nop[lw]? |nop$|^xchg\s+%ax,%ax$')
RELOC = re.compile(r'^([0-9a-f]{16})\s+[0-9a-f]+\s+(R_\w+)\s+(?:([0-9a-f]{16})\s+)?(.*)$')


def run(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout


def instructions(obj):
    """The instructions, and the number of the one at each address."""
    ins, at = [], {}
    for line in run('objdump', '-dw', '--no-show-raw-insn', obj).splitlines():
        part = line.split('\t')
        if len(part) < 2:
            if line.endswith('>:'):
                ins.append((None, line.split(' ', 1)[1]))
            continue
        addr = int(part[0].strip(' :'), 16)
        at[addr] = len(ins)
        text = re.sub(r'\s*#.*| +$', '', part[1])
        if not NOP.search(text):
            ins.append((addr, text))
    return ins, at


def relocations(obj):
    """Where each relocation is, and what it names: a symbol, or the
    place in its section when the symbol is local."""
    out = []
    local = {'', '<null>', '.text', '.rodata', '.data', '.bss'}
    for line in run('readelf', '-sW', obj).splitlines():
        part = line.split()
        if len(part) == 8 and part[4] == 'LOCAL':
            local.add(part[7])
    for line in run('readelf', '-rW', obj).splitlines():
        m = RELOC.match(line)
        if not m:
            continue
        name, sign, add = re.match(r'^(.*?)(?: ([+-]) ([0-9a-f]+))?$', m[4]).groups()
        add = int(add or '0', 16) * (-1 if sign == '-' else 1)
        value = int(m[3] or '0', 16)
        if name in local:
            if m[2] != 'R_X86_64_PLT32':
                out.append((m[2], 'local', value + add))
        else:
            out.append((m[2], name, add))
    return out


def normal(obj):
    ins, at = instructions(obj)
    text = []
    for n, (_, s) in enumerate(ins):
        m = BRANCH.match(s)
        if m and m[1] == 'call':
            s = 'call'
        elif m and int(m[2], 16) in at:
            s = f'{m[1]} {at[int(m[2], 16)] - n:+d}'
        text.append(s)
    head = run('objdump', '-h', obj)
    data = []
    for s in ('.rodata', '.data'):
        if re.search(rf' \{s} +(?!0{{8}}| )', head):
            data += [s] + run('objdump', '-s', '-j', s, obj).splitlines()[3:]
    return [text, relocations(obj), data]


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

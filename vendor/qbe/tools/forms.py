#!/usr/bin/env python3
"""Checks that the writers of machine code refuse what they have no code
for, and write the rest as the assembler does.

Run by `make forms`, with LLVM's assembler.  tools/forms.c says how.
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROW = 256
AS = {'amd64': 'x86_64', 'arm64': 'aarch64'}
bad = 0
for target, arch in AS.items():
    ran = subprocess.run(['tools/forms', target], capture_output=True, text=True)
    sys.stderr.write(ran.stderr[-4000:])
    bad += ran.returncode != 0
    with tempfile.TemporaryDirectory() as tmp:
        src, obj = Path(tmp, 'x.s'), Path(tmp, 'x.o')
        # each case has its own names of blocks, and no function
        src.write_text(re.sub(r'(?m)^(f:|\.(type|size|globl) .*|/\* end .*)$', '', ran.stdout))
        names = re.findall(r'(?m)^//case (.*)$', ran.stdout)
        lines = src.read_text().split('\n')
        out = subprocess.run(['llvm-mc', f'-triple={arch}-linux-gnu', '-mattr=+bmi,+bmi2,+lzcnt,+popcnt,+sse4.2,+avx2'
                              if arch == 'x86_64' else '-mattr=+neon', '-filetype=obj', '-o', obj, src],
                             capture_output=True, text=True).stderr
        seen = set()
        for at, why in re.findall(r'(?m)^[^\n]*?\.s:(\d+):\d+: error: (.*)$', out):
            n = int(at) - 1
            text = lines[n].strip()
            while not lines[n].startswith('//case'):
                n -= 1
            if n not in seen:
                seen.add(n)
                print(f'{target}: {lines[n][7:]}: {text}: {why}')
        bad += len(seen)
        if seen:
            continue
        code = []
        for sec in ['.text', '.ours']:
            path = Path(tmp, 'bytes')
            subprocess.run(['llvm-objcopy', '-O', 'binary', f'--only-section={sec}',
                            '--set-section-flags', f'{sec}=alloc', obj, path], check=True)
            data = path.read_bytes()
            code.append([data[n:n + ROW].rstrip(b'\xcc') for n in range(0, len(data), ROW)])
        assert len(code[0]) == len(code[1]) == len(names), [len(c) for c in code]
        for name, theirs, ours in zip(names, *code):
            if arch == 'aarch64':
                # the text starts with a hint, and has another trap at the end
                theirs, ours = theirs.removeprefix(b'\x5f\x24\x03\xd5')[:-4], ours[:-4]
            if theirs != ours:
                bad += 1
                print(f'{target}: {name}: {ours.hex()}, and the assembler has {theirs.hex()}')
sys.exit(bad != 0)

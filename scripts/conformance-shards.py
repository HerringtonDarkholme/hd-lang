#!/usr/bin/env python3
# /// script
# dependencies = ["xxhash"]
# ///
"""Regenerate the two CI shards from both complete Compare job logs.

A mode builds the cases of its determinism quarter twice and audits them, at
three to five times the cost of another case, and all modes but one take the
runtime cases alone. So each quarter of the runtime cases and of the others is
dealt out on its own, longest first, and every mode's two shards are even.

Needs `xxhash` (`uv run`, or `pip install xxhash`).
Cost: O(N log N) time, O(N) storage.
"""
import argparse
import csv
from decimal import Decimal
from pathlib import Path
import re

import xxhash

QUARTERS = 4


def quarter(path):
    """The share of `Determinism::threads` (selfhost/src/conformance/settings.hd)."""
    return (xxhash.xxh3_128_intdigest(path.encode()) & (1 << 64) - 1) % QUARTERS


def generate(logs, run, phases=None):
    times = {}
    for log in logs:
        text = Path(log).read_text()
        starts = re.findall(r"conformance-case-start\t([^\r\n]+)", text)
        completed = re.findall(r"conformance-case\t([^\t\r\n]+)\t([0-9.]+)", text)
        if not completed:
            raise ValueError(f"no completed case timings in log: {log}")
        if len(starts) != len(completed) or set(starts) != {path for path, _ in completed}:
            raise ValueError(f"incomplete case timing log: {log}")
        for path, seconds in completed:
            if path in times:
                raise ValueError(f"duplicate completed case: {path}")
            times[path] = int(Decimal(seconds) * 1_000_000)
    root = Path(__file__).resolve().parent.parent
    if phases is None:
        phases = {row['path']: row['phase'] for row in csv.DictReader(
            (root / 'spec/conformance/cases.tsv').open(), delimiter='\t')}
    if not times:
        raise ValueError('no completed case timings')
    known = [(path, micros, phases[path]) for path, micros in times.items() if path in phases]
    assignment = {}
    totals = {(kind, k): [0, 0] for kind in ('nonruntime', 'runtime') for k in range(QUARTERS)}
    for path, micros, phase in sorted(known, key=lambda row: (-row[1], row[0])):
        kind = 'runtime' if phase == 'runtime' else 'nonruntime'
        loads = totals[kind, quarter(path)]
        # The lighter shard of the quarter, then of the whole kind.
        shard = min(range(2), key=lambda i: (loads[i], sum(totals[kind, k][i] for k in range(QUARTERS)), i))
        assignment[path] = shard
        loads[shard] += micros
    lines = [f'# Measured Compare run {run}; regenerate: python3 scripts/conformance-shards.py --run RUN --logs JOB0.log JOB1.log',
             '# path\tmicroseconds\tshard; new/missing cases use stable path-hash fallback']
    lines += [f'{path}\t{micros}\t{assignment[path]}' for path, micros, phase in sorted(known)]
    return '\n'.join(lines) + '\n', totals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--logs', nargs=2, required=True)
    parser.add_argument('--run', required=True)
    parser.add_argument('--output', type=Path, default=Path(__file__).resolve().parent.parent / 'crates/hd_driver/tests/data/conformance-shards.tsv')
    args = parser.parse_args()
    table, totals = generate(args.logs, args.run)
    args.output.write_text(table)
    print(f'{len(table.splitlines()) - 2} measured cases; estimated worker-microseconds {totals}')


if __name__ == '__main__':
    main()

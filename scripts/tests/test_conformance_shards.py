"""Metadata-only guards for measured CI shard regeneration."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('conformance_shards', Path(__file__).parents[1] / 'conformance-shards.py')
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class MeasuredShards(unittest.TestCase):
    def logs(self, root, rows):
        paths = [root / 'zero.log', root / 'one.log']
        for index, path in enumerate(paths):
            path.write_text(''.join(f'conformance-case-start\t{name}\nconformance-case\t{name}\t{seconds}\n' for name, seconds in rows[index::2]))
        return paths

    def test_each_quarter_of_both_phase_selections_is_even_whatever_the_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rows = [(f'{kind}{i}', i % 9 + 1) for kind in 'rt' for i in range(200)]
            phases = {name: 'runtime' if name.startswith('r') else 'type' for name, _ in rows}
            table, loads = MODULE.generate(self.logs(root, rows), 'test', phases)
            self.assertEqual(len(loads), 2 * MODULE.QUARTERS)
            for zero, one in loads.values():
                self.assertGreater(zero, 0)
                self.assertLessEqual(abs(zero - one), 1000000)
            paths = [line.split('\t')[0] for line in table.splitlines() if not line.startswith('#')]
            self.assertEqual(sorted(paths), sorted(phases))
            self.assertEqual(len(paths), len(set(paths)))
            again, _ = MODULE.generate(self.logs(root, list(reversed(rows))), 'test', phases)
            self.assertEqual(table, again)

    def test_a_quarter_is_the_one_that_the_suite_builds_twice(self):
        # With `HD_CONFORMANCE_DETERMINISM=2/4` the first took five times as
        # long as without, and the second as long (2026-12-26).
        folder = 'lang/functions/parameters'
        self.assertEqual(MODULE.quarter(f'{folder}/tuple-vararg.hd'), 2)
        self.assertNotEqual(MODULE.quarter(f'{folder}/final-vararg.hd'), 2)

    def test_incomplete_log_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            logs = self.logs(root, [('r', 1)])
            logs[0].write_text(logs[0].read_text() + 'conformance-case-start\tunfinished\n')
            with self.assertRaisesRegex(ValueError, 'incomplete'):
                MODULE.generate(logs, 'test', {'r': 'runtime'})

    def test_empty_input_log_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            logs = self.logs(Path(directory), [('r', 1), ('s', 2)])
            logs[1].write_text('')
            with self.assertRaisesRegex(ValueError, 'no completed'):
                MODULE.generate(logs, 'test', {'r': 'runtime', 's': 'runtime'})

    def test_duplicate_completions_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            logs = self.logs(Path(directory), [('r', 1), ('r', 2)])
            with self.assertRaisesRegex(ValueError, 'duplicate'):
                MODULE.generate(logs, 'test', {'r': 'runtime'})


if __name__ == '__main__':
    unittest.main()

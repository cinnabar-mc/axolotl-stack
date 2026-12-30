import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from nethernet_report import MARKER


class ReportIsolation(unittest.TestCase):
    def test_only_matching_inputs_get_a_winner_or_go_ratio(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            metadata = dict(utc='test', rounds=3, count=1, os='test', architecture='x64',
                            processors=1, rust='rustc', go='go', go_cpu=1,
                            commit='test', corpus_commit='test', conditions='test')
            (root / 'metadata.json').write_text(json.dumps(metadata))
            (root / 'interop.json').write_text('[]')
            for number in range(1, 4):
                rows = []
                for name, recorded, measured in [
                    ('Spawn', 3476, 3488),
                    ('MixedRounds', 100, 101 if number == 1 else 100),
                    ('ItemStackRequest', 150, 150),
                    ('ServerTick', 2250, 2250),
                ]:
                    operation = 'decode' if name == 'ItemStackRequest' else 'decode_batch'
                    for side, size, ns in [('go', recorded, 100), ('contract', recorded, 80),
                                           ('rust-owned', measured, 200)]:
                        rows.append(dict(area='codec', name=name, operation=operation,
                                         implementation=side, payload_bytes=size, ns_per_op=ns))
                (root / f'{number}-codec.jsonl').write_text('\n'.join(map(json.dumps, rows)))
                (root / f'{number}-rust-codec.stderr.log').write_text(json.dumps(dict(
                    area='coverage', name='ItemStackRequest', implementation='rust-owned',
                    status='supported_decode_encode', input_changed=True)))
            report = root / 'report.md'
            subprocess.run([sys.executable, str(Path(__file__).with_name('report.py')),
                            str(root), str(report)], check=True)
            text = report.read_text(encoding='utf-8')
            for name in ('Spawn', 'MixedRounds', 'ItemStackRequest'):
                row = next(line for line in text.splitlines() if line.startswith(f'| {name} |'))
                self.assertIn('200.00', row)
                self.assertTrue(row.endswith('| different inputs |'), row)
                self.assertNotIn(f'- codec / {name} /', text)
            matched = next(line for line in text.splitlines() if line.startswith('| ServerTick |'))
            self.assertTrue(matched.endswith('| contract |'), matched)
            self.assertIn('- codec / ServerTick / decode_batch (rust-owned): 2.00× Go time', text)

    def test_previous_extra_round_does_not_change_current_median(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            metadata = dict(utc='test', rounds=3, count=1, os='test', architecture='x64',
                            cpu='test', processors=1, rust='rustc', go='go', go_cpu=1,
                            commit='test', corpus_commit='test', conditions='test')
            (root / 'metadata.json').write_text(json.dumps(metadata))
            for number, ns in enumerate((40, 50, 60, 9000), 1):
                for side, value in [('go', 100), ('rust', ns)]:
                    row = dict(area='codec', name='Text', operation='decode',
                               implementation='go' if side == 'go' else 'rust-owned', ns_per_op=value)
                    (root / f'{number}-{side}-codec.jsonl').write_text(json.dumps(row))
            (root / 'interop.json').write_text('[]')
            transport = f'{MARKER}\n\nNetherNet measurements\n'
            (root / 'report.md').write_text('Old codec report\n' + transport)
            result = subprocess.run([sys.executable, str(Path(__file__).with_name('report.py')),
                                     str(root), str(root / 'report.md')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            report = (root / 'report.md').read_text()
            self.assertTrue(report.endswith(transport))
            self.assertNotIn('Old codec report', report)
            summary = json.loads((root / 'summary.json').read_text())
            ours = next(row for row in summary['rows'] if row['implementation'] == 'rust-owned')
            self.assertEqual(ours['ns_per_op'], 50)
            self.assertEqual(ours['rounds'], 3)
            self.assertEqual(next(row for row in summary['rows'] if row['implementation'] == 'go')['ns_per_op'], 100)

    def test_cinnabar_and_contract_join_same_codec_rounds(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            metadata = dict(utc='test', rounds=3, count=100, split_count=10, os='test',
                            architecture='x64', cpu='test', processors=1, rust='rustc', go='go',
                            go_cpu=4, commit='test', corpus_commit='test', conditions='test')
            (root / 'metadata.json').write_text(json.dumps(metadata))
            for number in range(1, 4):
                for side, implementation, ns in [('rust', 'rust-owned', 200),
                                                  ('cinnabar', 'cinnabar', 100),
                                                  ('go', 'go', 300)]:
                    rows = [dict(area='codec', name='Text', operation='decode',
                                 implementation=implementation, ns_per_op=ns,
                                 payload_bytes=4096, allocs_per_op=2)]
                    if side == 'cinnabar':
                        rows.append(dict(area='codec', name='Text', operation='decode',
                                         implementation='contract', ns_per_op=50,
                                         payload_bytes=4096))
                    (root / f'{number}-{side}-codec.jsonl').write_text(
                        '\n'.join(map(json.dumps, rows)))
            (root / 'interop.json').write_text('[]')
            result = subprocess.run([sys.executable, str(Path(__file__).with_name('report.py')),
                                     str(root), str(root / 'report.md')], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            summary = json.loads((root / 'summary.json').read_text())
            contract = next(r for r in summary['rows'] if r['implementation'] == 'contract')
            self.assertEqual(contract['ns_per_op'], 50)
            self.assertEqual(contract['rounds'], 3)
            cinnabar = next(r for r in summary['rows'] if r['implementation'] == 'cinnabar')
            self.assertEqual(cinnabar['allocs_per_op'], 2)
            self.assertIn('| Text | decode | 200.00 | — | 50.00 | 100.00 | 300.00 | — | contract |',
                          (root / 'report.md').read_text())


if __name__ == '__main__':
    unittest.main()

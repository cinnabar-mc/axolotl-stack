"""Aggregate only observed benchmark rows; preserve missing public APIs as gaps."""
import json
import statistics
import sys
from pathlib import Path

from nethernet_report import MARKER


def median(rows, metric):
    values = [r[metric] for r in rows if isinstance(r.get(metric), (float, int))]
    return statistics.median(values) if values else None


def fmt(value):
    return '—' if value is None else f'{value:,.2f}'


def main():
    source, destination = map(Path, sys.argv[1:])
    metadata = json.loads((source / 'metadata.json').read_text(encoding='utf-8-sig'))
    rows = []
    for file in sorted(source.glob('[0-9]*-*.jsonl')):
        if not 1 <= int(file.name.split('-')[0]) <= metadata['rounds']:
            continue
        for line in file.read_text(encoding='utf-8-sig').splitlines():
            if line.strip():
                row = json.loads(line)
                row['round'] = int(file.name.split('-')[0])
                rows.append(row)
    if not rows:
        raise ValueError('No measured rows')
    excluded = set()
    upgraded = set()
    for log in source.glob('[0-9]*-*.stderr.log'):
        if not 1 <= int(log.name.split('-')[0]) <= metadata['rounds']:
            continue
        for line in log.read_text(encoding='utf-8-sig').splitlines():
            if not line.startswith('{'):
                continue
            record = json.loads(line)
            if record.get('area') != 'coverage':
                continue
            if record.get('input_changed'):
                upgraded.add(record['name'])
            if record.get('status') == 'unavailable':
                excluded.add((record['name'], record['implementation'], record.get('reason', 'no public typed API')))

    groups = {}
    # Check every round before taking medians, which can hide a changed fixture.
    inputs = {}
    for row in rows:
        key = row['area'], row['name'], row['operation'], row['implementation']
        groups.setdefault(key, []).append(row)
        changed = (row['area'] == 'codec' and row['name'] in upgraded
                   and row['implementation'] in ('rust-owned', 'rust-borrowed'))
        inputs.setdefault(key[:3], set()).add((row.get('payload_bytes'), changed))
    comparable = {key for key, variants in inputs.items()
                  if len(variants) == 1 and all(size is not None for size, _ in variants)}
    metrics = ('ns_per_op', 'allocs_per_op', 'bytes_per_op', 'payload_bytes',
               'msgs_per_sec', 'mb_per_sec')
    aggregate = [{**dict(zip(('area','name','operation','implementation'), key)),
                  **{metric: median(values, metric) for metric in metrics},
                  'rounds': len(values)} for key, values in sorted(groups.items())]
    (source / 'summary.json').write_text(json.dumps({'metadata': metadata, 'rows': aggregate}, indent=2))
    index = {(r['area'], r['name'], r['operation'], r['implementation']): r for r in aggregate}
    report = ['# Cross-implementation benchmark report', '',
              f"Measured UTC: {metadata['utc']}. Median of {metadata['rounds']} alternating rounds.", '',
              f"Machine: {metadata['os']} / {metadata['architecture']}; {metadata.get('cpu')}; {metadata['processors']} logical processors.",
              f"Toolchains: `{metadata['rust']}`; `{metadata['go']}`; Go GOMAXPROCS={metadata['go_cpu']}; Tokio multi-thread workers={metadata.get('rust_workers', 'not recorded')}.",
              f"Source base: `{metadata['commit']}`; protocolgen corpus: `{metadata['corpus_commit']}`.",
              f"Power plan maximum processor state (AC): {metadata.get('max_processor_state_ac', 'not recorded')} (below 100% disables turbo boost; compare only runs taken under the same setting).", '', metadata['conditions'], '',
              'Ratios are row-side/Go ns/op (below 1 is faster). Contract, Valentine and Cinnabar use the same custom-loop estimator in alternating rounds. Medians are descriptive, not significance tests.', '']
    if metadata['rounds'] < 5:
        report += ['**Exploratory record:** fewer than five alternating rounds. This is not the final exclusive-machine optimized-code comparison; do not use these measurements alone for optimization decisions.', '']
    if metadata.get('rust_release_profile'):
        report += [f"Release flags: {metadata['rust_release_profile']}.", '']
    if len(comparable) != len(inputs):
        report += ['Rankings and Go ratios require matching payload sizes and framing in every round.', '']
    ratios = []
    sides = ('rust-owned', 'rust-borrowed', 'contract', 'cinnabar', 'go', 'flate2-rust')
    for area in sorted({r['area'] for r in aggregate}):
        report += [f'## {area}', '']
        report += ['| Case | Operation | Valentine/jolyne owned ns/op | Valentine borrowed ns/op | Contract ns/op | Cinnabar ns/op | Go ns/op | flate2-rust ns/op | Fastest measured |',
                   '| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |']
        cases = sorted({(r['name'], r['operation']) for r in aggregate if r['area'] == area})
        for name, operation in cases:
            records = [index.get((area, name, operation, side)) for side in sides]
            available = [r for r in records if r is not None]
            if len(available) < 2:
                winner = 'unmatched'
            elif (area, name, operation) not in comparable:
                winner = 'different inputs'
            else:
                winner = min(available, key=lambda r: r['ns_per_op'])['implementation']
            report.append(f"| {name} | {operation} | " + ' | '.join(fmt(r['ns_per_op']) if r else '—' for r in records) + f' | {winner} |')
            if (area, name, operation) not in comparable:
                continue
            go = index.get((area, name, operation, 'go'))
            if go and go['ns_per_op']:
                ratios.extend((r['ns_per_op'] / go['ns_per_op'], area, name, operation, r['implementation']) for r in available if r['implementation'] != 'go')
        report += ['', '<details><summary>Allocation requests (median per round)</summary>', '',
                   '| Case | Operation | Side | allocs/op | allocated B/op |',
                   '| --- | --- | --- | ---: | ---: |']
        for r in (r for r in aggregate if r['area'] == area):
            report.append(f"| {r['name']} | {r['operation']} | {r['implementation']} | {fmt(r['allocs_per_op'])} | {fmt(r['bytes_per_op'])} |")
        report += ['', '</details>', '']
    report += ['## Corpus exclusions and API coverage', '',
               f"Corpus encoder: gophertunnel `85d4022854e1` (`v1.25.3-0.20261019151115-85d4022854e1`), as pinned by protocolgen retail/go.mod. Requested live-master reference: HashimTheArab/gophertunnel `80c811b6186016b3860c358368cfa47e507f26e9`. The newer corpus encoder is not silently substituted for the requested reference.", '',
               '| Case | Implementation | Excluded because |', '| --- | --- | --- |']
    for name, implementation, reason in sorted(excluded):
        report.append(f"| {name} | {implementation} | {str(reason).replace('|', '/').replace(chr(10), ' ')} |")
    report += ['', 'Borrowed encoding has no public API. Missing cells mean unavailable, not zero cost. Batch framing excludes typed packet decoding; callback-vs-owned API and compression backend asymmetries are documented in the READMEs. Jolyne has no public isolated encryption API.', '']
    report += ['', '## Highest measured optimization gaps', '']
    for ratio, area, name, operation, implementation in sorted(ratios, reverse=True)[:3]:
        report.append(f'- {area} / {name} / {operation} ({implementation}): {ratio:.2f}× Go time. Profile this measured boundary before attributing a cause.')
    report += ['', '## Limits and reproducibility', '',
               'See [README.md](README.md), [Go API caveats](go/CAVEATS.md), and [Rust API caveats](../../crates/bench-compare/README.md). Missing rows are not zero-cost operations: private transport internals and untyped borrowed variants cannot be compared through public APIs.', '',
               'Go GC accounting and Rust allocator accounting are not equivalent retained-memory measurements. Timing loops include destruction; Go GC may run during later iterations. Small timings on Windows depend on clock precision and scheduling. No production implementation was optimized for this run.', '',
               'Raw per-round JSONL, stderr, metadata and summary.json remain in the ignored results directory. Run `./tools/bench-compare/run.ps1` to regenerate.']
    if destination.exists():
        _, marker, section = destination.read_text(encoding='utf-8').partition(MARKER)
        if marker:
            report.extend(['', marker + section.rstrip()])
    destination.write_text('\n'.join(report) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()

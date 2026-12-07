#!/usr/bin/env python3
"""Compare ABBA timings and storage work; generated weights are evidence only."""
import json
from pathlib import Path
import re
import statistics

HERE = Path(__file__).resolve().parent
STORAGE = ('reads', 'repeat_reads', 'writes', 'repeat_writes')


def main():
    groups = {}
    for label in ('before-1', 'after-1', 'after-2', 'before-2'):
        for group in ('submissions', 'probes'):
            for batch in json.loads((HERE / label / group / 'results.json').read_text()):
                groups.setdefault(batch['benchmark'], {})[label] = batch
    comparison = {}
    for name, runs in groups.items():
        side = {}
        for prefix in ('before', 'after'):
            batches = [runs[f'{prefix}-{i}'] for i in (1, 2)]
            timings = [sample for batch in batches for sample in batch['time_results']]
            db = [sample for batch in batches for sample in batch['db_results']]
            counts = {tuple(sample[key] for key in STORAGE) for sample in db}
            assert len(counts) == 1, (name, prefix, counts)
            side[prefix] = dict(
                samples=len(timings), median_ms=statistics.median(s['extrinsic_time'] for s in timings) / 1e6,
                max_ms=max(s['extrinsic_time'] for s in timings) / 1e6,
                run_medians_ms=[statistics.median(s['extrinsic_time'] for s in b['time_results']) / 1e6
                                for b in batches],
                storage=dict(zip(STORAGE, next(iter(counts)))),
                proof_bytes=sorted({s['proof_size'] for s in timings + db}),
            )
        assert side['before']['storage'] == side['after']['storage'], (name, side)
        side['median_change_percent'] = (side['after']['median_ms'] / side['before']['median_ms'] - 1) * 100
        comparison[name] = side
    encoding = {}
    for version, log in [('baseline', 'baseline-encoding.log'), ('updated', 'pallet-tests.log')]:
        encoding[version] = {int(n): int(size) for n, size in re.findall(
            r'matrix_snapshot_bytes,(\d+),(\d+)', (HERE / log).read_text())}
    assert set(encoding['baseline']) == set(encoding['updated']) == {3, 63, 64, 128}
    for n, size in encoding['baseline'].items():
        assert size - encoding['updated'][n] == 8 * n + (1 if n < 64 else 2)
    summary = dict(encoding=encoding, measurements=comparison,
                   storage_access_counts_unchanged=True, installed_weights_unchanged=True)
    (HERE / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    for name, row in comparison.items():
        print(f"{name}: {row['before']['median_ms']:.6f} -> {row['after']['median_ms']:.6f} ms "
              f"({row['median_change_percent']:+.2f}%), proof "
              f"{row['before']['proof_bytes']} -> {row['after']['proof_bytes']}")


if __name__ == '__main__':
    main()

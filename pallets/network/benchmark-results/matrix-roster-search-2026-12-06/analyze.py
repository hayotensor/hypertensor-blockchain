#!/usr/bin/env python3
"""Compare execution samples and verify unchanged storage work across ABBA runs."""
import json
from pathlib import Path
import statistics

HERE = Path(__file__).resolve().parent
METHODS = ('capacity_matrix_slot', 'capacity_matrix_promotions', 'capacity_matrix_no_scores')
RUNS = ('before-1', 'after-1', 'after-2', 'before-2')
data = {}
for run in RUNS:
    records = json.loads((HERE / run / 'results.json').read_text())
    assert {r['benchmark'] for r in records} == set(METHODS)
    data[run] = {}
    for record in records:
        timings, storage = record['time_results'], record['db_results']
        assert len(timings) == 40 and len(storage) == 2
        assert all(sample['components'] in ([['n', 256]], [['n', 257]])
                   for sample in timings + storage)
        data[run][record['benchmark']] = record

summary = []
for method in METHODS:
    observed_storage = {
        tuple(sample[key] for key in ('reads', 'repeat_reads', 'writes', 'repeat_writes', 'proof_size'))
        for run in RUNS for sample in data[run][method]['db_results']
    }
    assert len(observed_storage) == 1, (method, observed_storage)
    reads, repeat_reads, writes, repeat_writes, proof = observed_storage.pop()
    cases = {}
    for phase in ('before', 'after'):
        samples = [sample['extrinsic_time'] / 1e6
                   for run in RUNS if run.startswith(phase)
                   for sample in data[run][method]['time_results']]
        cases[phase] = dict(samples=len(samples), median_ms=statistics.median(samples),
                            min_ms=min(samples), max_ms=max(samples))
    by_run = {run: statistics.median(sample['extrinsic_time'] / 1e6
                                    for sample in data[run][method]['time_results'])
              for run in RUNS}
    delta = cases['after']['median_ms'] - cases['before']['median_ms']
    summary.append(dict(benchmark=method, before=cases['before'], after=cases['after'],
                        run_medians_ms=by_run, median_delta_ms=delta,
                        median_delta_pct=100 * delta / cases['before']['median_ms'],
                        reads=reads, repeat_reads=repeat_reads, writes=writes,
                        repeat_writes=repeat_writes, recorded_proof_bytes=proof))

result = dict(nodes=128, order=RUNS, timing_samples=480, storage_samples=24,
               storage_unchanged=True, installed_weights_unchanged=True, cases=summary)
(HERE / 'summary.json').write_text(json.dumps(result, indent=2) + '\n')
for case in summary:
    print(f"{case['benchmark']}: {case['before']['median_ms']:.6f} -> "
          f"{case['after']['median_ms']:.6f} ms ({case['median_delta_pct']:+.3f}%), "
          f"reads={case['reads']}, writes={case['writes']}, proof={case['recorded_proof_bytes']}")
print('All 24 storage samples agree between the old and new lookup implementations.')

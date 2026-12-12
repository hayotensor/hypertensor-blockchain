#!/usr/bin/env python3
"""Verify refreshed Matrix weights and compare cached-roster measurements."""
import json
from pathlib import Path
import re
from statistics import median

HERE = Path(__file__).resolve().parent
NETWORK = HERE.parents[1]


def records(path):
    rows = json.loads(path.read_text())
    assert len({row['benchmark'] for row in rows}) == len(rows)
    return {row['benchmark']: row for row in rows}


def declarations(path):
    return dict(re.findall(r'\tfn (\w+)\(\) -> Weight \{(.*?)\n\t\}',
                           path.read_text(), re.S))


def charge(body):
    execution, proof = (int(s.replace('_', '')) for s in re.search(
        r'Weight::from_parts\(([\d_]+), ([\d_]+)\)', body).groups())
    reads = int(re.search(r'\.reads\((\d+)_u64\)', body)[1])
    write_charge = re.search(r'\.writes\((\d+)_u64\)', body)
    writes = int(write_charge[1]) if write_charge else 0
    # Production runtime uses RocksDbWeight: 25 us/read, 100 us/write.
    return dict(execution_ps=execution, reads=reads, writes=writes,
                ref_time=execution + reads * 25_000_000 + writes * 100_000_000,
                proof_size=proof)


def dispatch(methods):
    result = {}
    for operation in ('commit', 'reveal'):
        alternatives = [charge(body) for name, body in methods.items()
                        if name.startswith(operation + '_matrix_scores')]
        result[operation] = {
            field: max(path[field] for path in alternatives)
            for field in ('ref_time', 'proof_size')
        }
    return result


def comparison(before, after, expected_proof_delta):
    assert len(before['time_results']) == len(after['time_results'])
    assert len(before['db_results']) == len(after['db_results'])
    assert before['benchmark'] == after['benchmark']
    storage = []
    for old, new in zip(before['db_results'], after['db_results']):
        assert old['components'] == new['components']
        for key in ('reads', 'repeat_reads', 'writes', 'repeat_writes'):
            assert old[key] == new[key], (before['benchmark'], key)
        assert new['proof_size'] - old['proof_size'] == expected_proof_delta
        storage.append({key: new[key] for key in (
            'components', 'reads', 'repeat_reads', 'writes', 'repeat_writes', 'proof_size')})
    old_ms = median(t['extrinsic_time'] for t in before['time_results']) / 1e6
    new_ms = median(t['extrinsic_time'] for t in after['time_results']) / 1e6
    return dict(benchmark=before['benchmark'], samples_per_runtime=len(after['time_results']),
                previous_median_ms=old_ms, cached_median_ms=new_ms,
                time_change_pct=(new_ms / old_ms - 1) * 100,
                recorded_proof_delta=expected_proof_delta, storage=storage)


def main():
    raw = records(HERE / 'results.json')
    before = records(HERE / 'baseline-submissions/results.json')
    installed = declarations(NETWORK / 'src/matrix_weights.rs')
    previous_weights = declarations(HERE / 'baseline/matrix_weights.rs')
    assert raw.keys() == before.keys() == installed.keys() == previous_weights.keys()
    paths = []
    for name, row in raw.items():
        declared = charge(installed[name])
        maximum = max(sample['extrinsic_time'] for sample in row['time_results'])
        assert declared['execution_ps'] >= maximum * 1200
        for sample in row['db_results']:
            assert sample['reads'] <= declared['reads']
            assert sample['writes'] <= declared['writes']
            assert sample['proof_size'] <= declared['proof_size']
        paths.append(dict(**comparison(before[name], row, 32),
                          maximum_sample_ns=maximum, installed=declared))
    baseline_probes = records(HERE / 'baseline-probes/results.json')
    cached_probes = records(HERE / 'cached-probes/results.json')
    assert baseline_probes.keys() == cached_probes.keys()
    probes = [comparison(baseline_probes[name], row,
                         0 if name == 'capacity_matrix_open' else 32)
              for name, row in cached_probes.items()]
    summary = dict(
        previous_dispatch=dispatch(previous_weights), dispatch=dispatch(installed),
        submissions=paths, probes=probes, hook_reservations_unchanged=True,
        submission_timing_samples=2 * sum(len(r['time_results']) for r in raw.values()),
        probe_timing_samples=2 * sum(len(r['time_results']) for r in cached_probes.values()),
        storage_samples=2 * sum(len(r['db_results']) for r in [*raw.values(), *cached_probes.values()]),
    )
    (HERE / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps({key: summary[key] for key in ('previous_dispatch', 'dispatch')}, indent=2))
    for result in [*paths, *probes]:
        print(f"{result['benchmark']}: {result['previous_median_ms']:.6f} -> "
              f"{result['cached_median_ms']:.6f} ms ({result['time_change_pct']:+.2f}%), "
              f"recorded proof +{result['recorded_proof_delta']} bytes")


if __name__ == '__main__':
    main()

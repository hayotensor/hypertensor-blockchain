#!/usr/bin/env python3
"""Install only the standalone Matrix submission weight module.

FRAME's constant-component analysis uses medians, even with --output-analysis max.
Floor execution time at 120% of the largest measured sample for each path, retain
generated proof estimates and DB charges, and preserve both implementations.
Dispatch takes componentwise maxima across alternate paths, never their sum.
"""
import argparse
import importlib.util
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('matrix_benchmarks',
    Path(__file__).with_name('benchmark-matrix-submissions.py'))
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)
METHOD = re.compile(r'(\tfn (\w+)\(\) -> Weight \{)(.*?)(\n\t\})', re.S)
BASE = re.compile(r'Weight::from_parts\(([\d_]+), ([\d_]+)\)')


def calibrated(source, results, additional_results=(), report=None):
    assert {r['benchmark'] for r in results} == set(runner.METHODS)
    assert len(results) == len(runner.METHODS)
    floors = {}
    for row in results:
        times = row['time_results']
        assert times and row['db_results']
        assert all(not t['components'] for t in times + row['db_results'])
        # Measurements are ns; Weight ref_time is ps. Exact integer 20% margin.
        floors[row['benchmark']] = max(t['extrinsic_time'] for t in times) * 1200
    for additional in additional_results:
        assert {r['benchmark'] for r in additional} == set(runner.METHODS)
        assert len(additional) == len(runner.METHODS)
        for row in additional:
            assert row['time_results'] and row['db_results']
            assert all(not t['components'] for t in row['time_results'] + row['db_results'])
            floors[row['benchmark']] = max(floors[row['benchmark']],
                max(t['extrinsic_time'] for t in row['time_results']) * 1200)
    seen = dict.fromkeys(runner.METHODS, 0)

    def method(match):
        name = match[2]
        assert name in seen, name
        seen[name] += 1
        body = match[3]
        bases = list(BASE.finditer(body))
        assert len(bases) == 1, name
        original = int(bases[0][1].replace('_', ''))
        floor = max(original, floors[name])
        body = BASE.sub(lambda m: f'Weight::from_parts({floor:_}, {m[2]})', body, count=1)
        note = '\n\t\t// Execution floor: max(FRAME estimate, 120% of the largest measured sample).'
        return match[1] + note + body + match[4]

    installed = METHOD.sub(method, source)
    assert all(n == 2 for n in seen.values()), seen
    prefix = ('//! Matrix submissions only. Generated from verified compiled Wasm benchmarks.\n'
              '//! Execution floors applied by .maintain/install-matrix-submission-weights.py.\n'
              '//! Dispatch takes the maximum of success and rejection paths per dimension.\n')
    if report is not None:
        prefix += f'//! See {report}.\n'
    return prefix + installed.lstrip('\n').replace(
        '// For backwards compatibility and tests.', '// Fallback weights for pallet tests.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--check', action='store_true')
    parser.add_argument('--additional-results', type=Path, action='append', default=[])
    args = parser.parse_args()
    source = (args.directory / 'weights.rs').read_text()
    results = json.loads((args.directory / 'results.json').read_text())
    additional = [json.loads(path.read_text()) for path in args.additional_results]
    report = args.directory.resolve() / 'README.md'
    try:
        report = report.relative_to(ROOT / 'pallets/network')
    except ValueError:
        # Temporary campaigns need not pretend that their report is in the repository.
        report = None
    installed = calibrated(source, results, additional, report)
    destination = ROOT / 'pallets/network/src/matrix_weights.rs'
    if args.check:
        assert destination.read_text() == installed, 'Installed Matrix weights differ from generation'
        print('Installed Matrix weights reproduce exactly from raw results')
    else:
        destination.write_text(installed)
        print(f'Installed Matrix submission weights in {destination}')


if __name__ == '__main__':
    main()

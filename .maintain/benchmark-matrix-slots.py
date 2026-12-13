#!/usr/bin/env python3
"""Measure complete Matrix hooks at the production ceiling.

Builds/tests finish before compiled-Wasm timings. Runtime bounds and installed
weights remain unchanged. Reports actual charged weight separately from timings.
"""
import argparse
import csv
import importlib.util
import hashlib
import platform
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[1]
CASES = [f'matrix_slot_{case}'
         for case in ('dense', 'close_scores', 'failed_credits', 'reputation_cap',
                      'single_validator', 'nonlinear_voting')]


def source_hashes():
    paths = [ROOT / p for p in ('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml')]
    for directory in ('pallets', 'runtime'):
        paths.extend(p for p in (ROOT / directory).rglob('*')
                     if p.is_file() and 'benchmark-results' not in p.parts
                     and (p.suffix == '.rs' or p.name == 'Cargo.toml'))
    paths.extend(ROOT / '.maintain' / p for p in
                 ('benchmark-matrix-slots.py', 'capacity-generated-model.py', 'frame-weight-template.hbs'))
    return {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(paths)}


def analyze(out, nodes, repeat, runs):
    spec = importlib.util.spec_from_file_location('weight_models', ROOT / '.maintain/capacity-generated-model.py')
    models = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(models)
    runtime_log = (out / 'runtime-tests.log').read_text()
    limits = {name: (int(time), int(proof)) for name, time, proof in re.findall(
        r'matrix_weight_limit,(\w+),(\d+),(\d+)', runtime_log)}
    assert set(limits) == {'block', 'network_hook', 'normal', 'base_block'}
    block_time, block_proof = limits['block']
    hook_time, hook_proof = limits['network_hook']

    def weight(time, proof):
        return dict(ref_time=time, weight_ms=time / 1e9, proof_bytes=proof,
                    block_time_pct=100 * time / block_time,
                    block_proof_pct=100 * proof / block_proof)

    measurements = []
    for run in range(1, runs + 1):
        directory = out / f'run-{run}'
        fitted = models.models(directory / 'weights.rs')
        batches = json.loads((directory / 'results.json').read_text())
        assert len(batches) == len(CASES)
        assert {b['benchmark'] for b in batches} == set(CASES)
        for batch in batches:
            name = batch['benchmark']
            ts, ds = batch['time_results'], batch['db_results']
            assert len(ts) == 2 * repeat and len(ds) == 2
            for endpoint in (2 * nodes, 2 * nodes + 1):
                assert sum(s['components'] == [['n', endpoint]] for s in ts) == repeat
                assert sum(s['components'] == [['n', endpoint]] for s in ds) == 1
            times = [s['extrinsic_time'] / 1e6 for s in ts]
            reads, writes = max(s['reads'] for s in ds), max(s['writes'] for s in ds)
            # Benchmark time is nanoseconds; FRAME ref_time is picoseconds.
            time = max(s['extrinsic_time'] for s in ts) * 1000 + reads * 25_000_000 + writes * 100_000_000
            model = fitted[name]
            proof = max(model['base'][1] + model['slopes'].get('n', [0, 0])[1] * endpoint
                        for endpoint in (2 * nodes, 2 * nodes + 1))
            measurements.append(dict(run=run, nodes=nodes, benchmark=name,
                timing_samples=len(ts), storage_samples=len(ds),
                median_execution_ms=statistics.median(times), max_execution_ms=max(times),
                reads=reads, writes=writes, **weight(time, proof),
                recorded_proof_bytes=max(s['proof_size'] for s in ts + ds)))
    charges = []
    for case, count, time, proof in re.findall(r'matrix_hook_charge,(\w+),(\d+),(\d+),(\d+)',
                                              (out / 'charges.log').read_text()):
        assert int(count) == nodes
        charges.append(dict(case=case, nodes=nodes, **weight(int(time), int(proof))))
    assert len(charges) == len(CASES)
    assert {'matrix_slot_' + c['case'] for c in charges} == set(CASES)
    runtime_charge = re.findall(r'matrix_current_hook_charge,(\d+),(\d+),(\d+)', runtime_log)
    assert len(runtime_charge) == 1
    count, time, proof = map(int, runtime_charge[0])
    assert count == nodes
    # Independently match the funded pallet fixture to the actual Runtime configuration.
    assert all((c['ref_time'], c['proof_bytes']) == (time, proof) for c in charges)
    for row in measurements:
        assert row['ref_time'] <= time and row['proof_bytes'] <= proof
    assert time <= hook_time and proof <= hook_proof
    declared = {kind: dict(**weight(int(t), int(p)), encoded_bytes=int(length))
                for kind, t, p, length in re.findall(
                    r'matrix_current_declared,(\w+),(\d+),(\d+),(\d+)', runtime_log)}
    assert set(declared) == {'commit', 'reveal'}
    submissions = {kind: weight(nodes * call['ref_time'], nodes * call['proof_bytes'])
                   for kind, call in declared.items()}
    signed_blocks = {}
    for kind, count, before_time, before_proof, after_time, after_proof in re.findall(
            r'matrix_signed_block,(\w+),(\d+),(\d+),(\d+),(\d+),(\d+)', runtime_log):
        assert int(count) == nodes
        signed_blocks[kind] = dict(accepted=int(count),
            before=weight(int(before_time), int(before_proof)),
            after=weight(int(after_time), int(after_proof)),
            increment=weight(int(after_time) - int(before_time), int(after_proof) - int(before_proof)))
    assert set(signed_blocks) == {'commit', 'reveal'}
    epochs = re.findall(r'matrix_epoch_length,(\d+)', runtime_log)
    assert len(epochs) == 1
    epoch_blocks = int(epochs[0])
    round_time = time + sum(c['ref_time'] for c in submissions.values())
    round_proof = proof + sum(c['proof_bytes'] for c in submissions.values())
    summary = dict(nodes=nodes, runtime_limits={k: weight(*v) for k, v in limits.items()},
        epoch_blocks=epoch_blocks, charged_hook=weight(time, proof), charges=charges,
        measured_peak_time=max(measurements, key=lambda r: r['ref_time']),
        measured_peak_proof=max(measurements, key=lambda r: r['proof_bytes']),
        signed_calls=declared, all_node_submissions=submissions, actual_signed_blocks=signed_blocks,
        full_round_declared=weight(round_time, round_proof),
        average_per_block=weight(round_time / epoch_blocks, round_proof / epoch_blocks),
        timing_samples=sum(r['timing_samples'] for r in measurements),
        storage_samples=sum(r['storage_samples'] for r in measurements))
    for name, rows in [('measurements.csv', measurements), ('charged.csv', charges)]:
        with (out / name).open('w') as f:
            writer = csv.DictWriter(f, fieldnames=rows[0].keys())
            writer.writeheader()
            writer.writerows(rows)
    (out / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--repeat', type=int, default=20)
    parser.add_argument('--runs', type=int, default=2)
    args = parser.parse_args()
    if args.repeat < 1 or args.runs < 1:
        parser.error('--repeat and --runs must be positive')
    out, node = args.output.resolve(), args.node.resolve()
    out.mkdir(parents=True, exist_ok=False)
    env = os.environ.copy()
    env.pop('SKIP_WASM_BUILD', None)
    env.pop('WASM_TARGET_DIRECTORY', None)
    env.update(SKIP_PALLET_REVIVE_FIXTURES='1', SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1',
               CARGO_TARGET_DIR=str(ROOT / 'target'), WASM_BUILD_TYPE='release')

    def status(stage):
        (out / 'status.json').write_text(json.dumps(dict(stage=stage, pid=os.getpid(),
            updated_utc=datetime.now(timezone.utc).isoformat()), indent=2) + '\n')
        print(stage, flush=True)

    def run(stage, command):
        status(stage)
        command = [str(a) for a in command]
        with (out / 'commands.jsonl').open('a') as f:
            f.write(json.dumps(dict(command=command, log=f'{stage}.log')) + '\n')
        with (out / f'{stage}.log').open('w') as f:
            subprocess.run(command, cwd=ROOT, env=env, stdout=f, stderr=subprocess.STDOUT, check=True)

    try:
        hashes = source_hashes()
        nodes = int(re.search(r'pub const NetworkMaxMatrixSubnetNodesUpperBound: u32 = (\d+);',
                             (ROOT / 'runtime/src/configs/common.rs').read_text())[1])
        tests = ['cargo', 'test', '--locked', '--offline', '-p', 'pallet-network', '--features', 'runtime-benchmarks']
        run('benchmark-tests', tests + ['matrix'])
        run('charges', tests + ['matrix_hook_charge_report', '--', '--ignored', '--nocapture'])
        run('runtime-tests', ['cargo', 'test', '--locked', '--offline', '-p', 'hypertensor-runtime',
                             '--features', 'runtime-benchmarks', 'tests::matrix_capacity', '--', '--nocapture'])
        run('build', ['cargo', 'build', '--locked', '--offline', '-p', 'hypertensor-runtime', '--features', 'runtime-benchmarks'])
        runtime = out / 'runtime.wasm'
        shutil.copy2(ROOT / 'target/debug/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm', runtime)
        (out / '.gitignore').write_text('runtime.wasm\n')
        assert source_hashes() == hashes, 'Source changed during build/tests; rerun with stable inputs'
        manifest = dict(source_sha256=hashes, runtime_sha256=hashlib.sha256(runtime.read_bytes()).hexdigest(),
            node=str(node), node_sha256=hashlib.sha256(node.read_bytes()).hexdigest(), nodes=nodes,
            commit=subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
            host=platform.platform(), rustc=subprocess.check_output(['rustc', '--version'], text=True).strip(),
            wasm_build_type='release', methods=CASES, repeat=args.repeat, runs=args.runs,
            build_environment={k: env[k] for k in ('WASM_BUILD_TYPE', 'CARGO_TARGET_DIR',
                'SKIP_PALLET_REVIVE_FIXTURES', 'SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD')},
            production_bounds_unchanged=True, installed_weights_unchanged=True)
        (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        run('cpu', ['lscpu'])
        run('node-version', [node, '--version'])
        for i in range(1, args.runs + 1):
            directory = out / f'run-{i}'
            directory.mkdir()
            run(f'run-{i}/benchmark', [node, 'benchmark', 'pallet', '--runtime', runtime,
                '--genesis-builder', 'runtime', '--pallets', 'pallet_network',
                '--extrinsic', ','.join(CASES), '--extra', '--low', 2 * nodes, '--high', 2 * nodes + 1,
                '--steps', '2', '--repeat', args.repeat, '--min-duration', '0',
                '--wasm-execution', 'compiled', '--output-analysis', 'max', '--output-pov-analysis', 'max',
                '--template', ROOT / '.maintain/frame-weight-template.hbs',
                '--output', directory / 'weights.rs', '--json-file', directory / 'results.json'])
        assert source_hashes() == hashes, 'Source changed during measurements'
        status('analyzing')
        analyze(out, nodes, args.repeat, args.runs)
        status('complete')
    except BaseException as error:
        status(f'failed: {error}')
        raise


if __name__ == '__main__':
    main()

#!/usr/bin/env python3
"""Validate installed weights, focused runtime tests and the final optimized runtime."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
SKIP_NATIVE = dict(SKIP_WASM_BUILD='1', SKIP_PALLET_REVIVE_FIXTURES='1',
                   SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1')


def run(command, log, overrides):
    env = os.environ.copy()
    if 'WASM_BUILD_TYPE' in overrides:
        env.pop('SKIP_WASM_BUILD', None)
        env.pop('WASM_TARGET_DIRECTORY', None)
    env.update(overrides)
    with (HERE / 'validation-commands.jsonl').open('a') as stream:
        stream.write(json.dumps(dict(command=command, env=overrides)) + '\n')
    with (HERE / log).open('w') as stream:
        subprocess.run(command, cwd=ROOT, env=env, stdout=stream,
                       stderr=subprocess.STDOUT, check=True)
    print(log + ' passed', flush=True)


def main():
    run(['python3', '.maintain/install-matrix-submission-weights.py',
         str(HERE), '--check'], 'weight-check.log', {})
    run(['cargo', 'test', '--locked', '--offline', '-p', 'pallet-network',
         '--features', 'runtime-benchmarks', 'matrix'], 'matrix-tests-final.log', SKIP_NATIVE)
    assert 'test result: ok. 144 passed;' in (HERE / 'matrix-tests-final.log').read_text()
    for selector, log, expected in [
        ('tests::matrix_capacity', 'runtime-matrix-tests.log', 3),
        ('runtime_integrity_tests', 'runtime-integrity-tests.log', 1),
        ('tests::production::normal_extrinsic_admission_counts_hooks_in_both_weight_dimensions',
         'runtime-admission-tests.log', 1),
    ]:
        run(['cargo', 'test', '--locked', '--offline', '-p', 'hypertensor-runtime',
             '--features', 'runtime-benchmarks', selector], log, SKIP_NATIVE)
        assert f'test result: ok. {expected} passed;' in (HERE / log).read_text(), log
    run(['cargo', 'build', '--locked', '--offline', '-p', 'hypertensor-runtime',
         '--features', 'runtime-benchmarks'], 'final-build.log', dict(
             WASM_BUILD_TYPE='release', SKIP_PALLET_REVIVE_FIXTURES='1',
             SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1'))
    measured = json.loads((HERE / 'manifest.json').read_text())
    current = {path: hashlib.sha256((ROOT / path).read_bytes()).hexdigest()
               for path in measured['source_sha256']}
    changed = [path for path, digest in current.items()
               if digest != measured['source_sha256'][path]]
    assert changed == ['pallets/network/src/matrix_weights.rs'], changed
    runtime = ROOT / 'target/debug/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm'
    assert hashlib.sha256(runtime.read_bytes()).hexdigest() != measured['runtime_sha256']
    shutil.copy2(runtime, HERE / 'final-runtime.wasm')
    (HERE / 'final-manifest.json').write_text(json.dumps(dict(
        runtime_sha256=hashlib.sha256(runtime.read_bytes()).hexdigest(),
        source_sha256=current, wasm_build_type='release',
        changed_from_benchmark_input=changed), indent=2) + '\n')
    summaries = {
        name: [line for line in (HERE / name).read_text().splitlines()
               if line.startswith('test result:')]
        for name in ('matrix-tests.log', 'matrix-tests-final.log',
                     'pending-removal-tests.log', 'slot-tests.log',
                     'runtime-matrix-tests.log', 'runtime-integrity-tests.log',
                     'runtime-admission-tests.log')
    }
    (HERE / 'validation.json').write_text(json.dumps(dict(
        test_results=summaries, installed_weights_reproduce=True,
        final_optimized_runtime_built=True), indent=2) + '\n')
    print(json.dumps(summaries, indent=2), flush=True)


if __name__ == '__main__':
    main()

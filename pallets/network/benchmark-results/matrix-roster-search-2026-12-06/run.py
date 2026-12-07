#!/usr/bin/env python3
"""Compare verified 128-node Matrix settlement/opening against captured baseline Wasm."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
METHODS = ('capacity_matrix_slot', 'capacity_matrix_promotions', 'capacity_matrix_no_scores')


def run(command, log, env=None):
    command = [str(arg) for arg in command]
    with (HERE / 'commands.jsonl').open('a') as stream:
        stream.write(json.dumps(command) + '\n')
    with log.open('w') as stream:
        subprocess.run(command, cwd=ROOT, env=env, stdout=stream,
                       stderr=subprocess.STDOUT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--skip-build', action='store_true')
    args = parser.parse_args()
    baseline = HERE / 'baseline'
    optimized = HERE / 'optimized'
    optimized.mkdir(exist_ok=True)
    prior = json.loads((baseline / 'manifest.json').read_text())
    assert hashlib.sha256((baseline / 'runtime.wasm').read_bytes()).hexdigest() == prior['runtime_sha256']
    assert hashlib.sha256((baseline / 'settlement.rs').read_bytes()).hexdigest() == prior['source_sha256']['pallets/network/src/consensus/matrix/settlement.rs']
    changed = [path for path, digest in prior['source_sha256'].items()
               if hashlib.sha256((ROOT / path).read_bytes()).hexdigest() != digest]
    assert changed == ['pallets/network/src/consensus/matrix/settlement.rs'], changed
    if not args.skip_build:
        env = os.environ.copy()
        env.pop('SKIP_WASM_BUILD', None)
        env.pop('WASM_TARGET_DIRECTORY', None)
        env.update(WASM_BUILD_TYPE='release', SKIP_PALLET_REVIVE_FIXTURES='1',
                   SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1')
        run(['cargo', 'build', '--locked', '--offline', '-p', 'hypertensor-runtime',
             '--features', 'runtime-benchmarks'], HERE / 'build.log', env)
    wasm = ROOT / 'target/debug/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm'
    shutil.copy2(wasm, optimized / 'runtime.wasm')
    manifest = dict(runtime_sha256=hashlib.sha256(wasm.read_bytes()).hexdigest(),
                    wasm_build_type='release',
                    source_sha256={path: hashlib.sha256((ROOT / path).read_bytes()).hexdigest()
                                   for path in prior['source_sha256']})
    assert manifest['runtime_sha256'] != prior['runtime_sha256']
    (optimized / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    node = args.node.resolve()
    (HERE / 'experiment.json').write_text(json.dumps(dict(
        node=str(node), node_sha256=hashlib.sha256(node.read_bytes()).hexdigest(),
        nodes=128, methods=METHODS, repeat=20, order=['baseline', 'optimized', 'optimized', 'baseline'],
        bounds_and_installed_weights_unchanged=True), indent=2) + '\n')
    run(['lscpu'], HERE / 'cpu.txt')
    run([node, '--version'], HERE / 'node-version.txt')
    # Reverse the order on the second pair to reduce bias from host drift/warmup.
    for label, directory in [('before-1', baseline), ('after-1', optimized),
                             ('after-2', optimized), ('before-2', baseline)]:
        out = HERE / label
        out.mkdir(exist_ok=True)
        run([node, 'benchmark', 'pallet', '--runtime', directory / 'runtime.wasm',
             '--genesis-builder', 'runtime', '--pallets', 'pallet_network',
             '--extrinsic', ','.join(METHODS), '--extra', '--low', '256', '--high', '257',
             '--steps', '2', '--repeat', '20', '--min-duration', '0',
             '--wasm-execution', 'compiled', '--output-analysis', 'max',
             '--output-pov-analysis', 'max', '--template', ROOT / '.maintain/frame-weight-template.hbs',
             '--output', out / 'weights.rs', '--json-file', out / 'results.json'], out / 'run.log')
        print(label + ' complete', flush=True)


if __name__ == '__main__':
    main()

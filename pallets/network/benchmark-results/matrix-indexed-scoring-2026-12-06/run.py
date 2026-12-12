#!/usr/bin/env python3
"""Capture current-source Wasm and compare immutable baseline/updated inputs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
NODE = Path('/home/bob/hypertensor-blockchain-revive/target/release/hypertensor-node')
SUBMISSIONS = (
    'commit_matrix_scores', 'commit_matrix_scores_override', 'commit_matrix_scores_repeated',
    'reveal_matrix_scores', 'reveal_matrix_scores_override', 'reveal_matrix_scores_repeated',
    'reveal_matrix_scores_mismatch', 'reveal_matrix_scores_invalid',
)
PROBES = ('capacity_matrix_slot', 'capacity_matrix_sparse_rows', 'capacity_matrix_no_scores', 'matrix_slot_close_scores')


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(command, log, env=None):
    command = [str(x) for x in command]
    with (HERE / 'commands.jsonl').open('a') as stream:
        stream.write(json.dumps({'command': command, 'log': str(log.relative_to(HERE)),
                                 'env': env and {k: env[k] for k in BUILD_ENV}}) + '\n')
    with log.open('w') as stream:
        subprocess.run(command, cwd=ROOT, env=env, stdout=stream,
                       stderr=subprocess.STDOUT, check=True)


BUILD_ENV = dict(WASM_BUILD_TYPE='release', SKIP_PALLET_REVIVE_FIXTURES='1',
                 SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1',
                 CARGO_TARGET_DIR=str(ROOT / 'target'))


def capture(label):
    out = HERE / label
    out.mkdir(exist_ok=True)
    assert not (out / 'manifest.json').exists(), 'Do not overwrite captured evidence'
    sources = set(ROOT.glob('pallets/network/src/**/*.rs'))
    sources.update(ROOT.glob('runtime/src/**/*.rs'))
    sources.update(ROOT.glob('pallets/network-rpc-types/src/**/*.rs'))
    sources.update(ROOT.glob('**/Cargo.toml'))
    sources = {p for p in sources if 'target' not in p.parts}
    sources.update([ROOT / 'Cargo.lock', ROOT / '.maintain/frame-weight-template.hbs'])
    hashes = {str(p.relative_to(ROOT)): digest(p) for p in sorted(sources)}
    # Preserve editable inputs to isolate this task's diff from existing working-tree work.
    for name in hashes:
        if name.endswith('.rs'):
            dest = out / 'source' / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, dest)
    env = os.environ.copy()
    env.pop('SKIP_WASM_BUILD', None)
    env.pop('WASM_TARGET_DIRECTORY', None)
    env.update(BUILD_ENV)
    run(['cargo', 'build', '--locked', '--offline', '-p', 'hypertensor-runtime',
         '--features', 'runtime-benchmarks'], out / 'build.log', env)
    assert all(digest(ROOT / name) == value for name, value in hashes.items()), 'Source changed during build'
    wasm = ROOT / 'target/debug/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm'
    shutil.copy2(wasm, out / 'runtime.wasm')
    (out / 'manifest.json').write_text(json.dumps(dict(
        runtime_sha256=digest(wasm), source_sha256=hashes, wasm_build_type='release',
        node=str(NODE), node_sha256=digest(NODE), nodes=128,
        git_head=subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
    ), indent=2) + '\n')
    print(label + ' captured', flush=True)


def compare():
    for label in ('baseline', 'updated'):
        manifest = json.loads((HERE / label / 'manifest.json').read_text())
        assert digest(HERE / label / 'runtime.wasm') == manifest['runtime_sha256']
        assert digest(NODE) == manifest['node_sha256']
    before = json.loads((HERE / 'baseline/manifest.json').read_text())['source_sha256']
    after = json.loads((HERE / 'updated/manifest.json').read_text())['source_sha256']
    changed = sorted(name for name in before if before[name] != after[name])
    assert changed == ['pallets/network/src/consensus/matrix/math.rs',
                       'pallets/network/src/tests/matrix.rs'], changed
    for name in ('runtime/src/configs/common.rs', 'pallets/network/src/matrix_weights.rs',
                 'pallets/network/src/consensus/matrix/slot.rs',
                 'pallets/network/src/consensus/matrix/types.rs',
                 'pallets/network/src/consensus/matrix/mod.rs',
                 'pallets/network/src/consensus/matrix/settlement.rs',
                 'pallets/network/src/benchmarking.rs'):
        assert before[name] == after[name], name
    run(['lscpu'], HERE / 'cpu.txt')
    run([NODE, '--version'], HERE / 'node-version.txt')
    for label, version in [('before-1', 'baseline'), ('after-1', 'updated'),
                           ('after-2', 'updated'), ('before-2', 'baseline')]:
        for group, methods, repeat, bounds in [
            ('submissions', SUBMISSIONS, 50, []),
            ('probes', PROBES, 20, ['--low', '256', '--high', '257']),
        ]:
            out = HERE / label / group
            out.mkdir(parents=True, exist_ok=True)
            run([NODE, 'benchmark', 'pallet', '--runtime', HERE / version / 'runtime.wasm',
                 '--genesis-builder', 'runtime', '--pallets', 'pallet_network',
                 '--extrinsic', ','.join(methods), '--extra', '--steps', '2',
                 '--repeat', str(repeat), '--min-duration', '0', '--wasm-execution', 'compiled',
                 '--output-analysis', 'max', '--output-pov-analysis', 'max',
                 '--template', ROOT / '.maintain/frame-weight-template.hbs',
                 '--output', out / 'weights.rs', '--json-file', out / 'results.json', *bounds],
                out / 'run.log')
            print(f'{label}/{group} complete', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('stage', choices=('baseline', 'updated', 'compare'))
    args = parser.parse_args()
    compare() if args.stage == 'compare' else capture(args.stage)

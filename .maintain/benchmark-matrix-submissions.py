#!/usr/bin/env python3
"""Benchmark Matrix submissions against the production runtime without changing caps.

The output is a standalone Matrix weight module, not a replacement for weights.rs.
Raw generated methods include successful and rejected paths; dispatch takes their
componentwise maximum separately for commit and reveal.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
METHODS = (
    'commit_matrix_scores', 'commit_matrix_scores_override', 'commit_matrix_scores_repeated',
    'reveal_matrix_scores', 'reveal_matrix_scores_override', 'reveal_matrix_scores_repeated',
    'reveal_matrix_scores_mismatch', 'reveal_matrix_scores_invalid',
)


def run(command, out, name, env=None):
    command = [str(x) for x in command]
    with (out / 'commands.jsonl').open('a') as f:
        f.write(json.dumps(command) + '\n')
    with (out / name).open('w') as log:
        subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT,
                       check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--repeat', type=int, default=50)
    parser.add_argument('--skip-build', action='store_true')
    args = parser.parse_args()
    out = args.directory.resolve()
    out.mkdir(parents=True, exist_ok=True)
    node = args.node.resolve()
    if not args.skip_build:
        env = os.environ.copy()
        env.pop('SKIP_WASM_BUILD', None)
        env.pop('WASM_TARGET_DIRECTORY', None)
        env.update(CARGO_TARGET_DIR=str(ROOT / 'target'), WASM_BUILD_TYPE='release',
                   SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD='1',
                   SKIP_PALLET_REVIVE_FIXTURES='1')
        run(['cargo', 'build', '--locked', '--offline', '-p', 'hypertensor-runtime',
             '--features', 'runtime-benchmarks'], out, 'build.log', env)
    runtime = ROOT / 'target/debug/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm'
    # Preserve the exact input independently of later runtime builds.
    captured = out / 'runtime.wasm'
    shutil.copy2(runtime, captured)
    sources = ['Cargo.lock', 'pallets/network/src/lib.rs',
               'pallets/network/src/matrix_weights.rs',
               'pallets/network/src/consensus/matrix/mod.rs',
               'pallets/network/src/consensus/matrix/types.rs',
               'pallets/network/src/consensus/matrix/math.rs',
               'pallets/network/src/consensus/matrix/settlement.rs',
               'pallets/network/src/consensus/matrix/slot.rs',
               'pallets/network/src/consensus/matrix/policy.rs',
               'pallets/network/src/consensus/attestation/policy.rs',
               'pallets/network/src/consensus/policy.rs',
               'pallets/network/src/consensus/voting.rs',
               'pallets/network/src/utilities/owner.rs',
               'pallets/network/src/utilities/subnet_node.rs',
               'pallets/network/src/benchmarking.rs',
               'pallets/network/src/benchmarking/matrix.rs',
               'runtime/src/configs/common.rs', '.maintain/frame-weight-template.hbs',
               '.maintain/benchmark-matrix-submissions.py']
    manifest = dict(runtime_sha256=hashlib.sha256(captured.read_bytes()).hexdigest(),
                    node=str(node), node_sha256=hashlib.sha256(node.read_bytes()).hexdigest(),
                    source_sha256={p: hashlib.sha256((ROOT / p).read_bytes()).hexdigest()
                                   for p in sources},
                    commit=subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT,
                                                   text=True).strip(),
                    host=platform.platform(), methods=METHODS, repeat=args.repeat,
                    wasm_build_type='release', production_bounds_unchanged=True)
    (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    run(['lscpu'], out, 'cpu.txt')
    run([node, '--version'], out, 'node-version.txt')
    run([node, 'benchmark', 'pallet', '--runtime', captured,
         '--genesis-builder', 'runtime', '--pallets', 'pallet_network',
         '--extrinsic', ','.join(METHODS), '--extra', '--steps', '2',
         '--repeat', args.repeat, '--min-duration', '0', '--wasm-execution', 'compiled',
         '--output-analysis', 'max', '--output-pov-analysis', 'max',
         '--template', ROOT / '.maintain/frame-weight-template.hbs',
         '--output', out / 'weights.rs', '--json-file', out / 'results.json'], out, 'run.log')
    print(f'Matrix submission benchmarks saved to {out}', flush=True)


if __name__ == '__main__':
    main()

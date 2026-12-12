#!/usr/bin/env python3
"""Compare the captured runtimes without rewriting production source or weights."""
import hashlib
import json
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
PROBES = (
    'capacity_matrix_open', 'capacity_matrix_slot',
    'matrix_slot_dense_full_queue', 'capacity_matrix_no_scores',
)


def run(command, log):
    command = [str(arg) for arg in command]
    with (HERE / 'commands.jsonl').open('a') as stream:
        stream.write(json.dumps(command) + '\n')
    with log.open('w') as stream:
        subprocess.run(command, cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT,
                       check=True)


def main():
    current = json.loads((HERE / 'manifest.json').read_text())
    previous = json.loads((HERE / 'baseline/manifest.json').read_text())
    for runtime, manifest in [(HERE / 'runtime.wasm', current),
                              (HERE / 'baseline/runtime.wasm', previous)]:
        assert hashlib.sha256(runtime.read_bytes()).hexdigest() == manifest['runtime_sha256']
    node = Path(current['node'])
    assert hashlib.sha256(node.read_bytes()).hexdigest() == current['node_sha256']
    cases = [
        ('baseline-submissions', HERE / 'baseline/runtime.wasm', current['methods'],
         current['repeat'], []),
        ('baseline-probes', HERE / 'baseline/runtime.wasm', PROBES, 20,
         ['--low', '256', '--high', '257']),
        ('updated-probes', HERE / 'runtime.wasm', PROBES, 20,
         ['--low', '256', '--high', '257']),
    ]
    for label, runtime, methods, repeat, bounds in cases:
        out = HERE / label
        out.mkdir(exist_ok=True)
        run([node, 'benchmark', 'pallet', '--runtime', runtime,
             '--genesis-builder', 'runtime', '--pallets', 'pallet_network',
             '--extrinsic', ','.join(methods), '--extra', '--steps', '2',
             '--repeat', repeat, '--min-duration', '0', '--wasm-execution', 'compiled',
             '--output-analysis', 'max', '--output-pov-analysis', 'max',
             '--template', ROOT / '.maintain/frame-weight-template.hbs',
             '--output', out / 'weights.rs', '--json-file', out / 'results.json',
             *bounds], out / 'run.log')
        print(label + ' complete', flush=True)


if __name__ == '__main__':
    main()

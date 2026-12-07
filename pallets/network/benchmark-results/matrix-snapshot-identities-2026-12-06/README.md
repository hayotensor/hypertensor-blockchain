# Matrix round identity-map removal — 2026-12-06

`MatrixRound` stores each node's identity once, in the sorted `nodes` roster.
The persisted `identities: BTreeMap<u32, u32>` duplicated that roster and has
been removed. A binary-search helper now supplies identity and membership
lookups for commit/reveal authorization, score validation and calculation.
Settlement checks that roster IDs exactly match the frozen voting-weight keys,
including zero-weight nodes. Participation and emission eligibility counts use
`nodes.len()`.

Round opening still creates a temporary in-memory map for the unchanged shared
voting-weight helper. It is not persisted. The voting-weight map, original total
weight, immunity set, policies and cached roster hash remain in the snapshot.
The roster encoding, commitment tuple and hash format are unchanged. Pause and
resume cancellation still runs before score-row loading.

This is a new storage schema for the prelaunch project: no migration or legacy
decoder is added. Metadata-based clients read `nodes[].id` and
`nodes[].validator_id` instead of `identities`. The Matrix guide and RPC storage
contract document the layout.

The [isolated Rust implementation diff](implementation.patch) shows this task's
production, fixture and test changes independently of earlier working-tree
changes. It omits the temporary baseline encoding probe, which is retained in
the captured baseline test source. The baseline includes all earlier optimizations.

## Encoded storage

The removed field costs `8 × n + SCALE compact-length(n)` bytes for `n` nodes:
two `u32` values per entry and the map length. The test fixtures measure the
complete round encoding, including the compact-length boundary at 64 nodes.

| Nodes | Before (bytes) | After (bytes) | Saved (bytes) |
| ---: | ---: | ---: | ---: |
| 3 | 452 | 427 | 25 |
| 63 | 2,612 | 2,107 | 505 |
| 64 | 2,651 | 2,137 | 514 |
| 128 | 4,955 | 3,929 | 1,026 |

At 128 nodes, every round snapshot is **1,026 bytes smaller**. This saving is
independent of the voting-weight values and immunity-set size. The complete
snapshot sizes above refer to the encoding test fixtures.

The number of database operations is unchanged: the map was part of an existing
storage value. Loading that value decodes fewer bytes and no longer allocates
the duplicate identity map; opening writes a smaller value. This changes the
payload size, not the number of keys read or written.

## Compiled-Wasm comparison

The run order is baseline, updated, updated, baseline (ABBA). All cases use the
production 128-node ceiling. Eight submission paths each have 50 timing samples
per run. Opening, dense settlement plus opening, and no-score settlement plus
opening each use two component values (`256`, `257`), both selecting 128 nodes,
with 20 repetitions per value. The comparison therefore includes **2,080 timing
samples and 56 storage samples**.

Execution times below are pooled medians in milliseconds, measured on the
recorded host. They exclude database weight allowances and are not percentages
of the block budget.

| Path | Before (ms) | After (ms) | Change |
| --- | ---: | ---: | ---: |
| Commit, default hotkey | 0.236841 | 0.210830 | -10.98% |
| Commit, override hotkey | 0.210662 | 0.198406 | -5.82% |
| Duplicate commit | 0.193309 | 0.185239 | -4.18% |
| Reveal, default hotkey | 0.231414 | 0.221501 | -4.28% |
| Reveal, override hotkey | 0.230387 | 0.228738 | -0.72% |
| Duplicate reveal | 0.211851 | 0.186717 | -11.86% |
| Reveal mismatch | 0.261512 | 0.198841 | -23.96% |
| Invalid reveal scores | 0.209230 | 0.184615 | -11.76% |
| Opening | 2.003833 | 1.919719 | -4.20% |
| Dense settlement + opening | 19.441993 | 18.333296 | -5.70% |
| No-score settlement + opening | 2.637717 | 2.464717 | -6.56% |

All pooled medians were lower in this comparison. These are host measurements,
not a guarantee of the same improvement on every validator. Individual runs and
outliers vary; [summary.json](summary.json) retains per-run medians, maxima and
sample counts. **Installed submission weights and hook reservations are unchanged**,
so this change does not claim a larger admitted transaction capacity or a lower
charged block weight.

## Storage accesses and proof sizes

Reads, repeated reads, writes and repeated writes match exactly between versions
for every measured path. Recorded proof sizes fall by 1,026 bytes wherever the
existing round is read. The opening-only proof is unchanged: it reads an absent
round key before writing the smaller new snapshot. These are measured proof
sizes, separate from the unchanged installed proof allowances.

| Path | Reads | Repeated reads | Writes | Repeated writes | Before proof (bytes) | After proof (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Commit, default hotkey | 16 | 1 | 3 | 0 | 14,331 | 13,305 |
| Commit, override hotkey | 15 | 1 | 3 | 0 | 13,524 | 12,498 |
| Duplicate commit | 13 | 0 | 0 | 0 | 14,346 | 13,320 |
| Reveal, default hotkey | 17 | 1 | 3 | 0 | 15,098 | 14,072 |
| Reveal, override hotkey | 16 | 1 | 3 | 0 | 14,291 | 13,265 |
| Duplicate reveal | 13 | 0 | 0 | 0 | 14,224 | 13,198 |
| Reveal mismatch | 14 | 0 | 0 | 0 | 15,074 | 14,048 |
| Invalid reveal scores | 13 | 0 | 0 | 0 | 14,186 | 13,160 |
| Opening | 404 | 129 | 4 | 0 | 196,115 | 196,115 |
| Dense settlement + opening | 1,449 | 533 | 401 | 0 | 561,409 | 560,383 |
| No-score settlement + opening | 538 | 137 | 7 | 0 | 204,700 | 203,674 |

## Validation

The selected pallet tests pass **353 tests**, with zero failures and one opt-in
test ignored. Coverage includes Matrix math and storage, authorization, hotkey
rotation, zero-weight participants, sparse rosters, immunity, history cleanup,
global pause/resume, emission allocation, reputation and rewards. The selected
runtime checks pass **5 tests**, with zero failures and one opt-in capacity
report ignored. They cover the 128-node ceiling, signed transaction overhead,
block capacity, runtime integrity and hook-aware admission.

New and updated regression checks cover:

- Missing and wrong-validator roster members at the first, middle and last
  positions, rejected by both commit and reveal without storage writes.
- Missing/extra weight keys, foreign immune-node IDs, unsorted rosters and
  duplicate node IDs, rejected before rewards or reputation changes.
- SCALE round trips and measured snapshot sizes at 3, 63, 64 and 128 nodes.
- Existing independent commitment encoding and frozen-roster hash vectors.

Both optimized runtime Wasm builds succeeded. Source hashes confirm that the
current code matches the measured updated runtime. Scoped Rust formatting and
whitespace checks pass. Commands, environment overrides and results are retained
in [validation-commands.jsonl](validation-commands.jsonl),
[validation.json](validation.json), [pallet-tests.log](pallet-tests.log) and
[runtime-tests.log](runtime-tests.log).

## Evidence and reproduction

The runner uses the same benchmark node binary for both runtime versions and
verifies its hash plus each captured Wasm hash. All builds and test compilations
finished before timing began. Runtime bounds, submission weights and Matrix
hook declarations match between captures. The generated partial weight files
are measurement artifacts; they are not installed.

[commands.jsonl](commands.jsonl) records every build and benchmark invocation.
[baseline/manifest.json](baseline/manifest.json) and
[updated/manifest.json](updated/manifest.json) record Wasm, node and source hashes.
The `source/` directories retain before/after copies of the twelve changed Rust
inputs; the manifests retain hashes for all captured inputs. The isolated patch
excludes the temporary baseline encoding probe. [cpu.txt](cpu.txt) and
[node-version.txt](node-version.txt) identify the host and benchmark binary.

From the repository root, with the recorded captured Wasm files available:

```sh
python3 pallets/network/benchmark-results/matrix-snapshot-identities-2026-12-06/run.py compare
python3 pallets/network/benchmark-results/matrix-snapshot-identities-2026-12-06/analyze.py
```

`run.py baseline` and `run.py updated` build and capture the corresponding source
version and refuse to overwrite its manifest. Rebuilding requires the matching
source version; the runner never restores or rewrites production source. The
benchmark node path is recorded in `run.py` and the manifests. Wasm binaries are
ignored locally; raw JSON, logs, generated partial weights and input hashes are
retained in the report directory. Each `before-*`/`after-*` directory contains
both submission and probe results.

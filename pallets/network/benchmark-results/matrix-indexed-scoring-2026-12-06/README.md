# Indexed Matrix scoring — 2026-12-06

Matrix settlement calculates per-node totals, accuracy, performance and reward
shares with roster-aligned vectors. It resolves scorer positions once and walks
each sorted score row against the sorted roster to resolve target positions.
A flat `u32` cache reuses those positions during the accuracy pass. Submitted
scores remain borrowed from the loaded rows. The cache and column totals are
released before allocating reward-normalization scratch space.

The three normalization passes use vectors and retain largest-remainder
allocation, breaking equal remainders by ascending node ID explicitly, even if
input positions are shuffled. The calculation builds `MatrixResult.nodes` as
the existing node-ID-keyed map once at the end. A scorer's frozen voting weight
is looked up once while preparing its row; inner scoring loops do not search
maps. Reputation threshold arithmetic is unchanged.

This work happens after settlement's existing validation and cancellation checks.
Commit/reveal handlers, score storage, snapshot/result encoding, commitment
hashing, registration/replacement rules and installed weights are unchanged.
The baseline includes the user's registration replacement fix. The new sparse
benchmark is identical in both measured runtime builds.

[implementation.patch](implementation.patch) isolates this task's production,
test, benchmark and guide changes from the rest of the working tree. The
production scoring change is in `consensus/matrix/math.rs`; the benchmark
addition is `capacity_matrix_sparse_rows`.

## Correctness

Before replacing the scorer, the test corpus captured complete `MatrixResult`
fingerprints for 64 deterministic cases at each of 3, 4, 7, 16, 63, 64, 127 and
128 nodes. The new implementation matches all **512 cases exactly**, including
all node metrics, reward weights, outcome, participant count and revealed weight.
The corpus constructs raw scores independently of the normalization helper.
It includes missing and empty rows, sparse target sets, explicit zeros, zero and
maximum voting totals, full-width scores, tiny accuracy thresholds, blend
endpoints, sibling identities, and IDs with gaps including 0 and `u32::MAX`.

[golden-results.json](golden-results.json) and
[baseline-golden.log](baseline-golden.log) retain the captured expectations. The
production code contains no fallback or reference implementation. A separate
regression verifies that shuffled normalization inputs award a leftover Q18 unit
to the lowest positive node ID, not the first vector position or a zero-valued
lower ID. Existing tests cover accepted settlement, malformed evidence, immunity,
reputation, rewards, pause/resume and Matrix registration/replacement.

## Temporary memory and work

The index cache requests exactly four bytes for each submitted score entry;
there is no allocation sized by the largest node ID and no padded dense matrix.

| 128-node case | Cached target positions | Cache payload (bytes) |
| --- | ---: | ---: |
| Complete rows | 16,256 | 65,024 |
| Two targets per scorer | 256 | 1,024 |
| No rows | 0 | 0 |

Other working vectors grow with roster size. These are exact index-buffer
payload sizes, not measurements of total peak allocator usage: the vectors also
replace intermediate trees, and allocator overhead is separate. This report
makes no claim that overall peak memory is lower.

For `N` nodes, `R` nonempty rows and `E` submitted entries, target matching scans
at most `R × N` roster positions and caches `E` indexes. Subsequent score accesses
are direct indexing. Dense rows therefore avoid the repeated tree searches in
the former `O(E log N)` scoring loops. Sparse rows still pay for their roster
scans; the sparse benchmark measures that tradeoff. Normalization retains its
remainder sorts, and constructing the final map still has a cost.

## Benchmark method

Both captured runtimes use optimized Wasm, the same benchmark node binary and
the production 128-node ceiling. The runner verifies input and binary hashes.
Runtime configuration, commit/reveal code, snapshot/result types, settlement,
benchmark fixtures and installed weights are identical between captures; only
the scoring implementation and native tests differ.

The run order is baseline, updated, updated, baseline (ABBA), after compilation
and tests finish. Each submission path has 50 timing samples per run. Each slot
probe has 20 repetitions for each of two component values (`256`, `257`), both
selecting 128 nodes. Four probes cover dense settlement plus opening, two-target
sparse settlement plus opening, no-score settlement plus opening, and the full
slot with closely agreeing full-width scores. The latter exercises the accuracy
curve's division for comparable entries.

Execution medians below are compiled-Wasm milliseconds on the recorded host.
They exclude database weight allowances and are not percentages of block weight.

The completed comparison contains **2,240 timing samples and 64 storage samples**.

| Slot case | Before (ms) | After (ms) | Change |
| --- | ---: | ---: | ---: |
| Dense settlement + opening | 17.944261 | 17.301366 | -3.58% |
| Sparse settlement + opening (two targets each) | 8.906605 | 9.133610 | +2.55% |
| No-score settlement + opening | 2.551562 | 2.518448 | -1.30% |
| Full slot with closely agreeing scores | 24.715438 | 23.142211 | -6.37% |

The pooled dense and full-slot medians improve, while sparse settlement is
**2.55% slower**. The experiment does not establish an improvement for every
case. Run-to-run variation is substantial: updated full-slot medians are
27.157 and 22.013 ms, while the baseline runs are 24.830 and 24.572 ms. The
updated sparse runs are 9.432 and 8.605 ms, versus 8.761 and 8.950 ms before.
These are observed execution times on this host, not universal speed guarantees.

**Installed submission weights and hook reservations remain unchanged.** No
increase in admitted block capacity or reduction in charged weight is claimed.

## Submission controls

Commit/reveal source is unchanged and none of the new index preparation executes
there. Its control timings also vary, so their differences should not be
attributed to extra indexing during submission.

| Path | Before (ms) | After (ms) | Change |
| --- | ---: | ---: | ---: |
| Commit, default hotkey | 0.253555 | 0.220920 | -12.87% |
| Commit, override hotkey | 0.226892 | 0.203000 | -10.53% |
| Duplicate commit | 0.208608 | 0.193525 | -7.23% |
| Reveal, default hotkey | 0.244869 | 0.263060 | +7.43% |
| Reveal, override hotkey | 0.254065 | 0.237530 | -6.51% |
| Duplicate reveal | 0.211998 | 0.189107 | -10.80% |
| Reveal mismatch | 0.243105 | 0.213808 | -12.05% |
| Invalid reveal scores | 0.205895 | 0.198196 | -3.74% |

## Storage work

Every benchmark has identical reads, repeated reads, writes, repeated writes
and recorded proof sizes before and after. The vectors and index cache are
in-memory data; this change adds no persistent keys or encoded fields.

| Path | Reads | Repeated reads | Writes | Repeated writes | Recorded proof (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dense settlement + opening | 1,449 | 533 | 401 | 0 | 560,287 |
| Sparse settlement + opening (two targets each) | 1,449 | 533 | 401 | 0 | 240,031 |
| No-score settlement + opening | 538 | 137 | 7 | 0 | 203,614 |
| Full slot with closely agreeing scores | 1,462 | 797 | 531 | 0 | 560,427 |
| Commit, default hotkey | 16 | 1 | 3 | 0 | 13,279 |
| Commit, override hotkey | 15 | 1 | 3 | 0 | 12,498 |
| Duplicate commit | 13 | 0 | 0 | 0 | 13,294 |
| Reveal, default hotkey | 17 | 1 | 3 | 0 | 14,046 |
| Reveal, override hotkey | 16 | 1 | 3 | 0 | 13,265 |
| Duplicate reveal | 13 | 0 | 0 | 0 | 13,172 |
| Reveal mismatch | 14 | 0 | 0 | 0 | 14,022 |
| Invalid reveal scores | 13 | 0 | 0 | 0 | 13,134 |

## Validation

The selected pallet suite passes **368 tests**, with zero failures and one
opt-in test ignored. After correcting the Wasm-only macro import, both focused
scoring tests pass again, including the complete 512-case reference comparison.
All **5 selected runtime checks** pass, with zero failures and one opt-in capacity
report ignored. These cover runtime integrity, the 128-node ceiling, signed
transaction overhead, block capacity and hook-aware admission. Both captured
optimized Wasm builds succeed; the final capture includes the corrected import.

Changed Rust files pass the pinned rustfmt check, and scoped `git diff --check`
passes. Source hashes verify that the current inputs match the measured updated
runtime. [validation.json](validation.json), [pallet-tests.log](pallet-tests.log),
[final-scoring-tests.log](final-scoring-tests.log) and
[runtime-tests.log](runtime-tests.log) record the checks and their limits.

## Evidence and reproduction

[commands.jsonl](commands.jsonl) records build and benchmark commands;
[validation-commands.jsonl](validation-commands.jsonl) records test and check
commands. [summary.json](summary.json) retains per-run and pooled medians,
maximum samples, storage counts and recorded proof sizes. The generated partial
weight files are retained as measurements and are not installed.

[baseline/manifest.json](baseline/manifest.json) and
[updated/manifest.json](updated/manifest.json) identify the source inputs, Wasm
and benchmark node. Archived source copies preserve the task-start files and
the two Rust files that differ between the baseline and updated captures. The
new sparse benchmark is preserved in both builds' source archives.
[cpu.txt](cpu.txt) and [node-version.txt](node-version.txt) identify the host.

With the captured Wasm files present locally, from the repository root:

```sh
python3 pallets/network/benchmark-results/matrix-indexed-scoring-2026-12-06/run.py compare
python3 pallets/network/benchmark-results/matrix-indexed-scoring-2026-12-06/analyze.py
```

The `baseline` and `updated` runner stages build the corresponding source version
and refuse to overwrite its manifest. Rebuilding requires matching source; the
runner never restores production files. The node path is recorded in the runner
and manifests. Wasm files are ignored locally. JSON, generated partial weights,
logs and input hashes are retained. An initial Wasm compile exposed a missing
`no_std` macro import; its log is preserved in `failed-no-std-build/`. The final
capture includes the corrected import and successful build.

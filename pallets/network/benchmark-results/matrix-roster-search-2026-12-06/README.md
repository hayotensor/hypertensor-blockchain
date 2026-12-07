# Matrix settlement roster lookup — 2026-12-06

Settlement checks eligible scorers against the round's frozen roster with one
forward pass. The existing strict-order/unique-ID guard runs first. Each located node
must still have the snapshotted validator ID and Active classification; missing
or inconsistent evidence still cancels the round before scoring or payments.
Node IDs may have gaps, and the eligible scorer set may be a subset of the roster.

The scorer map is a `BTreeMap`, which orders scorer IDs. A roster iterator advances
to each requested ID and never restarts, visiting each roster entry at most once
during the identity check. Missing IDs, including IDs in gaps, are rejected.
This check is O(n + s) for n roster nodes and s eligible scorers. No new storage,
snapshot fields, heap allocations, or storage lookups are introduced. Row-target
validation, scoring, rewards, reputation rules and the installed weights are
unchanged.

## Regression checks

The Matrix-filtered suite reports **140 passed, zero failed and one opt-in test
ignored**, including successful native maximum-population and full-queue
benchmark checks. The three new regression tests exercise:

- Missing roster entries, wrong validator IDs, Probation scorers and Queued
  scorers, at the first, middle and last roster positions. They use no submitted
  rows so cancellation must come from the scorer snapshot check, and verify
  unchanged node stake/reputation, no pending removal, and retained allocation.
- Unsorted rosters and duplicate IDs, including duplicates where every eligible
  scorer still exists.
- Accepted settlement with IDs `[1, 3, 4]` and each two-scorer subset, covering
  skipped roster entries before, between and after eligible scorers. The
  non-scoring worker receives rewards; live node `2`, outside the frozen roster,
  does not receive this round's rewards.

`validation-command.json` records the test command and build environment. After
expanding the accepted-subset test to all three two-scorer subsets, that test
also passes separately; `subset-validation-command.json` and `subset-tests.log`
record this final check.
Changed Rust files pass the pinned rustfmt check, and `git diff --check` passes.

## Compiled-Wasm comparison

The baseline is the captured optimized runtime from the policy-split campaign,
including its calibrated submission weights. Its hash and recorded source hashes
are verified before each experiment. The production source change is confined
to the scorer lookup in settlement. Runtime bounds remain at 128 Matrix nodes.

The existing extra benchmarks exercise settlement plus opening the next round:

| Case | Roster | Eligible scorers | Submitted rows |
| --- | ---: | ---: | ---: |
| `capacity_matrix_slot` | 128 Active | 128 | 128 dense rows |
| `capacity_matrix_promotions` | 3 Active + 125 Probation | 3 | 3 dense rows |
| `capacity_matrix_no_scores` | 128 Active | 128 | None |

Each invocation uses two adjacent benchmark parameter values, `256` and `257`,
both selecting 128 nodes, and 20 repetitions per value. The run order is baseline,
optimized, optimized, baseline. This produces 480 timing samples and 24 storage
samples across the three cases. These are measurements on the recorded machine,
not a guarantee of identical timing on every validator. The generated partial
weight files are retained as evidence and are not installed.

`summary.json` records pooled and per-run medians and storage measurements.
`analyze.py` verifies equal storage reads, repeated reads, writes, repeated writes
and recorded proof sizes across all samples for each case. Execution timing is
separate from those storage/proof measurements and from reserved block weight.

The final forward-pass implementation produced these pooled medians. These are
**execution times for settlement plus opening**, not percentages of block weight.
Reads, writes and recorded proof sizes were identical before and after.

| Case | Previous median (ms) | Forward-pass median (ms) | Time change | Reads | Writes | Recorded proof (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 Active, dense rows | 18.581 | 18.822 | +1.29% | 1,583 | 401 | 607,188 |
| 3 Active + 125 Probation | 6.580 | 6.954 | +5.70% | 835 | 404 | 260,114 |
| 128 Active, no rows | 3.735 | 3.847 | +3.00% | 672 | 7 | 250,517 |

These measurements do **not** demonstrate faster overall settlement. The two
forward-pass runs varied, particularly for promotions (6.639 and 7.604 ms) and
no-score rounds (3.704 and 4.171 ms). The experiment does not establish how much
of the difference comes from host variation versus the implementation. Its
confirmed benefit is eliminating repeated roster visits in this validation
step; the practical timing tradeoff remains visible above. There is no measured
basis here for lowering the installed hook reservations.

## Implementation tradeoff

The first binary-search replacement inside settlement's validation expression passed
the same tests but increased the pooled dense-case execution median from
18.829 ms to 20.291 ms (+7.76%). Its complete evidence and source are retained in
`direct-inline/`. A binary-search helper isolated with `#[inline(never)]` also
regressed in its comparison: 18.226 ms to 21.093 ms (+15.73%) in the dense case.
Its complete evidence and source are retained in `binary-helper/`. These runs
establish the measured regressions, not their compiler-level cause.

The forward pass preserves the original lookup conditions while avoiding repeated
scans and binary-search jumps. With 128 eligible nodes it visits 128 roster entries
instead of 8,256; the strict-order check remains a separate pass. With three
scorers at the start of a 128-node roster it visits three entries instead of six
for repeated scans. This work reduction applies to scorer validation, not the
entire Matrix calculation. This change does not recalibrate the conservative
Matrix hook envelope.

## Reproduction

With the captured baseline Wasm present locally, from the repository root:

```sh
python3 pallets/network/benchmark-results/matrix-roster-search-2026-12-06/run.py \
  --node /path/to/hypertensor-node
python3 pallets/network/benchmark-results/matrix-roster-search-2026-12-06/analyze.py
```

The runner builds optimized Wasm before starting timings, preserves input hashes,
and records every command in `commands.jsonl`. It does not rewrite production
source, limits or weights. `baseline/settlement.rs` preserves the previous lookup
implementation; the captured baseline Wasm comes from the preceding report's
`final-runtime.wasm`. Wasm binaries are ignored locally. JSON results, generated
partial weights, source/input hashes, CPU information and logs are retained.

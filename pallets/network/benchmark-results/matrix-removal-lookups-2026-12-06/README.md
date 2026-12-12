# Matrix removal lookups — 2026-12-06

Matrix commit/reveal validation now calls `has_pending_subnet_node_removal` for
the submitting node. It checks the admitted set first and the queued set when
needed, without building a third merged set. Successful submissions still decode
both stored sets. A node marked in the admitted set can be rejected without
loading the queued set. Quarantine remains live on every submission.

Round opening still loads and merges the sets once to filter its roster. It now
uses `resolve_consensus_validator_ids` for the canonical election list, avoiding
the second load, decode and merge performed by `effective_consensus_validator_ids`.
The final scorer filter still requires Active classification and election-list
membership. Pending IDs cannot re-enter because they are already absent from
the filtered roster.

Only the two Matrix call sites change. Shared removal helpers, Attestation,
storage layouts, snapshot/hash encoding and off-chain commitments are unchanged.
The ordering of authorization, round checks and quarantine rejection is preserved.

## Regression checks

The Matrix-filtered suite passes **144 tests**, with one opt-in test ignored.
The separate pending-removal and mechanism-slot suites pass **18** and **7** tests.
New regression coverage checks:

- Admitted, queued and overlapping markers reject commits without writing a
  commitment. Other nodes' markers do not block a healthy submitter.
- Quarantine introduced after committing blocks reveal, retains the commitment
  and writes no row. Clearing the marker permits the same matching reveal;
  the frozen round is unchanged.
- Opening filters both removal sets while retaining the election-list and
  Active-classification requirements. Unordered/duplicate slots, stale IDs,
  Probation nodes and Active nodes missing from the election list are covered.
  The previous round remains unchanged and the new roster hash matches its nodes.

After installing the refreshed weights, the Matrix suite passes all 144 tests
again. Five focused runtime checks pass: three Matrix capacity/transaction tests,
runtime integrity, and normal extrinsic admission across both weight dimensions.
The opt-in capacity-report test remains ignored. These results are recorded in
`validation.json` and the individual logs; this change did not rerun the entire
unrelated pallet/runtime test suites.

The final optimized Wasm build succeeds, and its recorded source hashes match
the benchmark input except for the refreshed weight module.
`final-manifest.json` identifies the captured final runtime. Installed weights
reproduce exactly from the raw benchmark results. Changed Rust files pass the
pinned rustfmt check, and `git diff --check` passes.

## Benchmark method

The baseline is the preceding roster-hash campaign's final optimized runtime,
including its cached hash and installed submission weights. Its recorded source
hashes and Wasm hash were verified before editing. `baseline/mod.rs` preserves
the exact previous Matrix call sites. `manifest.json` records the new optimized
benchmark input, including the shared helpers it calls.

All eight existing submission benchmarks use 128-node snapshots, maximum subnet
metadata, all other admitted nodes pending removal and a full queued-removal set.
They cover default/override hotkeys, successful calls, duplicates and late reveal
rejections, with 50 timing samples and one storage sample per path and runtime.

Four existing probes compare opening, dense settlement plus opening, the dense
full slot with 64 queued nodes, and no-score settlement plus opening. Two adjacent
components (`256`, `257`) both select 128 nodes, with 20 repetitions each. These
opening/slot fixtures do not populate the pending-removal sets; they test removal
of redundant reads even when those sets are empty. Submission fixtures exercise
the populated-set lookup. All probes preserve identical fixture logic between
the baseline and updated runtime.

Submission weights retain the existing calibration policy: at least 120% of each
path's largest measured execution sample, plus generated database/proof charges.
Each dispatch takes the componentwise maximum across its alternative paths.
Matrix weights remain separate from Attestation. Probe-generated partial weights
are evidence only; the provisional Matrix hook reservations are unchanged.

## Results

Across 800 submission timing samples, 320 probe timing samples and 32 storage
samples, every measured proof size and unique read/write count is unchanged.
Submission repeated-access counts also match. Each opening/slot probe records
**two fewer repeated reads**, confirming that the second retrieval of each
pending-removal set is gone. This does not remove either key from the proof or
reduce the generated unique-database-read allowance.

Installed dispatch declarations, including production database allowances:

| Dispatch | Previous ref-time weight (ms) | New ref-time weight (ms) | Proof allowance (bytes), unchanged |
| --- | ---: | ---: | ---: |
| Commit | 1.4935904 | 1.1192912 | 18,253 |
| Reveal | 1.2082920 | 1.2101328 | 19,005 |

These are millisecond-equivalent **weights**, excluding signed extensions and
block overhead. They are different from raw execution timings. Charged execution
floors continue to cover every new sample with the existing 20% margin; the
decrease in commit weight is a result of recalibration, not a guarantee that all
validators execute commits proportionally faster.

Measured compiled-Wasm execution medians:

| Path | Previous (ms) | Direct lookup (ms) | Change |
| --- | ---: | ---: | ---: |
| Commit, default hotkey | 0.259873 | 0.217495 | -16.31% |
| Commit, override hotkey | 0.254447 | 0.246063 | -3.29% |
| Duplicate commit | 0.244170 | 0.210536 | -13.77% |
| Reveal, default hotkey | 0.276289 | 0.268923 | -2.67% |
| Reveal, override hotkey | 0.256920 | 0.257763 | +0.33% |
| Duplicate reveal | 0.229315 | 0.204875 | -10.66% |
| Reveal mismatch | 0.253987 | 0.241151 | -5.05% |
| Invalid reveal scores | 0.240175 | 0.218850 | -8.88% |
| Opening | 3.809064 | 3.661738 | -3.87% |
| Dense settlement + opening | 20.843011 | 21.199275 | +1.71% |
| Dense full slot + 64 queued | 21.639201 | 20.629443 | -4.67% |
| No-score settlement + opening | 4.297875 | 4.348533 | +1.18% |

Most submission paths were faster in this comparison, but whole-slot timing did
not improve consistently. These host-specific measurements do not isolate
compiler/layout effects from host variation. The confirmed work reductions are
eliminating the merged temporary set on submissions and removing the duplicate
set retrieval/merge at opening. `summary.json` includes all measured counts,
medians, maxima and verified installed declarations. This campaign does not
recalculate the earlier twelve-subnet capacity projections.

## Reproduction

With the captured baseline Wasm present locally, run from the repository root:

```sh
python3 .maintain/benchmark-matrix-submissions.py \
  pallets/network/benchmark-results/matrix-removal-lookups-2026-12-06 \
  --node /path/to/hypertensor-node
python3 pallets/network/benchmark-results/matrix-removal-lookups-2026-12-06/compare.py
python3 .maintain/install-matrix-submission-weights.py \
  pallets/network/benchmark-results/matrix-removal-lookups-2026-12-06
python3 pallets/network/benchmark-results/matrix-removal-lookups-2026-12-06/analyze.py
python3 pallets/network/benchmark-results/matrix-removal-lookups-2026-12-06/validate.py
```

`commands.jsonl` records benchmark commands. `validation-commands.jsonl` records
test/build commands and environment overrides. Raw results, generated weights,
input manifests and logs are retained; captured Wasm binaries are ignored locally.

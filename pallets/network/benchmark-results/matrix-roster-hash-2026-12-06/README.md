# Snapshotted Matrix roster hash — 2026-12-06

Each `MatrixRound<Hash>` stores `roster_hash` alongside its sorted `nodes`.
Opening computes the hash from the final roster once, immediately before storing
the snapshot under `(subnet_id, subnet_epoch)`. Opening an existing round returns
without overwriting it. Reveal verification uses that round's stored hash.
The same round key and existing history cleanup retain and remove both fields
together; there is no additional storage key or read.

The commitment tuple, SCALE encoding, hash algorithm and encoding test vector
are unchanged. Off-chain nodes can read `roster_hash` through current runtime
metadata or independently derive it from that round's frozen `nodes`. They still
calculate their individual score/salt commitments. Live membership changes and
new rounds cannot change the snapshot used by an already-submitted commitment.

The cached hash adds 32 encoded bytes per round in this runtime. It avoids
rehashing the roster on every reveal that reaches commitment verification.
Opening pays for one roster hash even if nobody reveals. No migration or
alternative legacy decoding path is introduced.

## Validation

The initial Matrix-filtered suite passes 142 tests, with one opt-in test ignored.
It includes the unchanged independent commitment encoding vector, a new check
that removes a target after an independently constructed commit and successfully
reveals against the original snapshot, and rejection of a commitment using a
different roster hash. The following round receives its own hash while the old
snapshot and commitment remain intact. Subnet, epoch and scorer binding, hotkey
rotation and failed-reveal retry checks also pass.

After installing the refreshed weights, the complete pallet suite passes
**1,421 tests** (two opt-in tests ignored). All **88 runtime unit tests** and the
runtime integration test pass. These include signed Matrix block capacity,
transaction overhead, independent consensus limits and block-budget checks.
`validation-commands.jsonl` records commands and environment overrides;
`weight-check.log` confirms that the installed Matrix weight module reproduces
exactly from the new benchmark results.
The final optimized Wasm build also succeeds. `final-manifest.json` identifies
the captured runtime and verifies that its recorded sources differ from the
benchmark input only in the refreshed weight module. The final runtime hash is
`fb4e9bd2547904a91711d8c0828e65f64a0f093f2979d77203c3dd621d4d62bd`.
`validation.json` summarizes test outcomes; changed Matrix modules/tests pass
the pinned rustfmt check, and `git diff --check` passes.

Benchmark fixtures verify stored hashes against their rosters outside measured
execution, including maximum populations and queued nodes. The round storage
type uses the runtime's hash type; scoring arithmetic only acquires a generic
type parameter and its algorithm is unchanged.

## Benchmark method

The baseline is the verified optimized runtime from the preceding roster-search
campaign, including the forward-pass settlement change and installed submission
weights. `baseline/manifest.json` identifies it. `manifest.json` identifies the
new optimized benchmark input and source hashes.

All eight submission paths use the production 128-node ceiling, maximum subnet
metadata, pending removals, default and override hotkeys, dense score rows,
duplicate calls and late reveal rejection paths. Each path receives 50 timing
samples and one storage sample for each runtime.

Four additional probes cover opening, settlement plus opening, the complete
dense slot with 64 queued nodes, and settlement plus opening without scores.
Each uses two adjacent component values (`256`, `257`), both selecting 128 nodes,
with 20 repetitions each. These partial generated weights are evidence only.
The provisional Matrix hook reservations remain separate from submission weights.

Execution times are measurements of compiled Wasm on the recorded host, distinct
from database charges and proof allowances. The installed submission weights
retain the existing policy of at least 120% of each path's largest measured
execution sample, with generated database and proof charges. Dispatch takes the
componentwise maximum of its alternative paths, never their sum.

## Results

The comparison contains 800 submission timing samples, 320 probe timing samples
and 32 storage samples. All database counts, including repeated accesses, are
unchanged. Each submission and each settlement/slot probe has exactly 32 extra
recorded proof bytes. The opening probe has unchanged proof size: it reads an
absent round key before writing the new, 32-byte-larger snapshot.

The installed dispatch declarations are below. Reference time includes the
production database allowance and is expressed in millisecond-equivalent weight
units; it is not the raw execution timing shown later.

| Dispatch | Previous ref-time weight (ms) | New ref-time weight (ms) | Previous proof allowance (bytes) | New proof allowance (bytes) |
| --- | ---: | ---: | ---: | ---: |
| Commit | 1.4006696 | 1.4935904 | 18,221 | 18,253 |
| Reveal | 1.3455092 | 1.2082920 | 18,973 | 19,005 |

These exclude signed-transaction extensions and block overhead. The hook
reservation formulas are unchanged. This campaign does not recalculate the
earlier twelve-subnet capacity projections.

Measured compiled-Wasm execution medians:

| Path | Previous (ms) | Cached hash (ms) | Change |
| --- | ---: | ---: | ---: |
| Commit, default hotkey | 0.220657 | 0.315436 | +42.95% |
| Commit, override hotkey | 0.207118 | 0.242052 | +16.87% |
| Duplicate commit | 0.200799 | 0.199133 | -0.83% |
| Reveal, default hotkey | 0.262249 | 0.250661 | -4.42% |
| Reveal, override hotkey | 0.229500 | 0.240445 | +4.77% |
| Duplicate reveal | 0.202265 | 0.198829 | -1.70% |
| Reveal mismatch | 0.204866 | 0.224021 | +9.35% |
| Invalid reveal scores | 0.197432 | 0.204466 | +3.56% |
| Opening | 3.306374 | 3.281298 | -0.76% |
| Dense settlement + opening | 18.602971 | 17.959457 | -3.46% |
| Dense full slot + 64 queued | 18.172095 | 18.184013 | +0.07% |
| No-score settlement + opening | 3.677163 | 3.945491 | +7.30% |

This single comparison does not establish a consistent overall execution speedup
or isolate host variation from compiler/layout effects. In particular, commit
never performed roster hashing, so its timing difference is not saved hashing
work. The definite changes are one stored hash per round, reuse during reveal,
and the 32-byte storage/proof increase. Refreshed execution floors use all new
submission samples, including the slower ones; no unfavorable samples are
discarded. `summary.json` records the medians, maxima, storage counts and verified
installed allowances.

## Reproduction

With the captured baseline Wasm present locally, run from the repository root:

```sh
python3 .maintain/benchmark-matrix-submissions.py \
  pallets/network/benchmark-results/matrix-roster-hash-2026-12-06 \
  --node /path/to/hypertensor-node
python3 pallets/network/benchmark-results/matrix-roster-hash-2026-12-06/compare.py
python3 .maintain/install-matrix-submission-weights.py \
  pallets/network/benchmark-results/matrix-roster-hash-2026-12-06
python3 pallets/network/benchmark-results/matrix-roster-hash-2026-12-06/analyze.py
python3 pallets/network/benchmark-results/matrix-roster-hash-2026-12-06/validate.py
```

`commands.jsonl` records the benchmark commands. `analyze.py` verifies calibrated
weights against all new submission samples and compares before/after storage
counts and proof sizes. Wasm binaries are ignored locally; raw JSON, generated
weights, source hashes and logs are retained.

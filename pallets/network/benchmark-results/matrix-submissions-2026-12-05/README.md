# Matrix submission weight calibration — 2026-12-05

Matrix commit and reveal now use the dedicated generated
[`matrix_weights.rs`](../../src/matrix_weights.rs) module through
`Config::MatrixWeightInfo`. Their previous shared provisional submission allowance
has been removed. Attestation weights, Matrix settlement reservations, the
128-node ceiling and consensus behavior are unchanged. Matrix configuration calls
retain a separately named conservative administration allowance.

## Installed charges

The runtime uses a componentwise maximum of successful and rejected paths for
each call. It does not add alternative paths together or combine commit and
reveal weights. Reference time includes configured database charges; proof size
is a separate resource limit. These numbers are declared weights, not wall time.

| Charge | Commit | Reveal, 127 scores |
| --- | ---: | ---: |
| Dispatch reference time, including RocksDB | 1.3176592 ms | 1.7228532 ms |
| Dispatch proof allowance | 18,513 bytes | 19,265 bytes |
| Signed transaction reference time | 1.9134462 ms | 2.3186402 ms |
| Signed transaction proof allowance | 27,340 bytes | 30,634 bytes |
| Former signed reference time | 29.745787 ms | 29.745787 ms |
| Former signed proof allowance | 139,899 bytes | 142,441 bytes |

Signed examples include native transaction extensions, base extrinsic weight and
encoded-length proof charges, using nonce 1,000,000 and the envelopes from the
runtime capacity report. Encoding and extension choices can change this overhead.
Smaller Matrix rounds and shorter reveals still reserve the calibrated maximum
because each submission loads the entire immutable round snapshot.

## Benchmark coverage and calibration

Both runs used verified, optimized, compiled Wasm against the production bounds.
Each run contains 50 timing samples for each of eight cases, plus one storage
sample per case: **800 timing samples and 16 storage samples in total**.

- A full 128-node immutable snapshot, including identity and voting-weight maps.
- Maximum subnet name, repository, description and miscellaneous metadata.
- 127 other admitted nodes pending removal and 64 queued removal markers. Physical
  cleanup clears these markers before freeing membership capacity, so admitted
  pending removals cannot accumulate beyond the Matrix population. A successful
  caller is not itself quarantined.
- A prior network resume, exercising the extra slot lookup. The final run stores
  `NetworkPaused = false`, covering the populated flag after resume; the preliminary
  run uses the absent default. The final proof estimates cover both runs.
- Both validator-hotkey lookup and node-hotkey override paths.
- Successful commits and duplicate commits against an existing commitment.
- Successful dense reveals with full-width u128 scores and 127 peers.
- Duplicate reveals against an existing dense row, a wrong salt that fails after
  complete validation/hashing, and a maximum-length 128-entry input that fails on
  its final target. These rejection paths have their own timing/proof samples.

These fixed-size production benchmarks are separate from the population-scaling
capacity probes. Fixture construction is outside measured execution. The shared
setup helpers do not charge Attestation execution to Matrix calls.

FRAME's constant-component analysis uses median execution samples, including
with `--output-analysis max`. The installation script therefore floors each
generated execution estimate at **120% of the largest sample for that path across
both runs**. It preserves generated proof estimates and database read/write
charges. Dispatch then takes the largest reference time and largest proof across
its alternate paths. This retains a measured timing margin without retaining
the obsolete 25 ms execution constant or 128 KiB submission proof allowance.

`weight-summary.json` records the installed estimates, read/write counts and
per-call maxima. Its checks confirm that both campaigns' timing samples, storage
proof samples and database counts fit the installed declarations. Runtime
integrity checks require recalibration before increasing the covered ceilings:
128 Matrix nodes, 64 queued nodes, and 1,024-byte vector/URL limits.

This is benchmark calibration on the recorded machine, not a guarantee of
wall-clock timing on every validator or a live multi-subnet load test.

## Reproduction and evidence

Run from the repository root, using a benchmark executable built against the
pinned SDK:

```sh
python3 .maintain/benchmark-matrix-submissions.py /tmp/matrix-submissions \
  --node /path/to/hypertensor-node
python3 .maintain/install-matrix-submission-weights.py /tmp/matrix-submissions
```

The runner builds optimized Wasm, preserves its hash and input copy, runs all
eight cases with proof recording and verification, and generates a partial
weight file. **Do not copy this partial file over the shared `weights.rs`.**
The installer only writes the dedicated Matrix module.

To reproduce this checkout's exact installed module from the retained campaigns:

```sh
python3 .maintain/install-matrix-submission-weights.py \
  pallets/network/benchmark-results/matrix-submissions-2026-12-05 \
  --additional-results pallets/network/benchmark-results/matrix-submissions-2026-12-05/preliminary/results.json \
  --check
```

Remove `--check` to install. `weights.rs` here is the unadjusted CLI output;
`results.json` holds raw timing/storage results. `preliminary/` preserves the
first run. `manifest.json` records the benchmark input hashes, while the installed
module is generated afterward from those measurements. Captured Wasm inputs are
local ignored files; their hashes, source hashes and exact commands are retained.

## Validation

- All 1,411 pallet tests passed, including the eight production submission
  benchmark cases; two opt-in research reports were ignored.
- All 88 runtime unit tests and one integration test passed. The opt-in
  declaration-report test also passed separately.
- All 36 collective-pallet tests passed. The final optimized Wasm runtime rebuilt
  successfully with the installed weights; `installed-manifest.json` records its
  hash and the final source hashes.
- The runtime executed 128 signed commits and, in a separate block, 128 signed
  dense reveals, each alongside a reservation of the entire Network hook budget.
  Every call succeeded, nonces and stored submissions matched, both block weight
  limits held, and the revealed round settled successfully.
- The installed module reproduces exactly from the retained results. All 800
  timing samples fit with the explicit execution margin; all 16 storage samples
  fit the generated proof estimates and database counts.
- Eighteen periodic transaction schedules were independently checked for exact
  submission counts, phase windows, time, proof and encoded-length constraints.
  The compiled runtime's Matrix declarations match the installed generated
  weights plus transaction overhead.
- The shared `weights.rs` file is byte-for-byte unchanged, and all seven
  non-Matrix transaction declarations in the runtime report are unchanged.

## Updated twelve-subnet projections

The [previous analysis](../twelve-subnet-capacity-2026-12-05/README.md) used the
provisional submission weights. Its four-Matrix-subnet transaction bottleneck
does not apply to the newly installed weights.

For comparison, this rerun keeps the same workload and reservations: 128 active
nodes per subnet; 300 ordinary user transactions per block (3,000 users each
transacting once per minute); 90% transfers and 10% delegated staking; 40% of
both block weight dimensions reserved per Matrix settlement, 20% per Attestation
settlement, full Network reservations in the four global slots, and another
100 ms / 1 MiB reserved in every block. These settlement percentages are planning
assumptions. The actual current 128 + 64 Matrix hook charge remains 30.49% of
full-block time and 25.48% of proof.

| Matrix / Attestation subnets | Average Normal computational capacity left, % of full block | Average Normal proof capacity left, % of full block | Complete periodic schedule |
| --- | ---: | ---: | --- |
| 0 / 12 | 44.07% | 28.24% | Fits |
| 1 / 11 | 42.60% | 28.63% | Fits |
| 2 / 10 | 41.14% | 29.02% | Fits |
| 3 / 9 | 39.68% | 29.41% | Fits |
| 6 / 6 | 35.28% | 30.58% | Fits |
| 12 / 0 | 26.50% | 32.92% | Fits |

These are independent resource limits, averaged across the entire 20-block
epoch after all modeled work. They are not percentages to add, or guaranteed
spare space in each individual block. Different transaction types consume the
remaining time and proof at different rates.

One full Matrix subnet now requires 541.707 ms of signed submission weight per
epoch, versus 7,614.921 ms previously. Twelve Matrix subnets plus the user workload
require 609.994 ms per block on average, against the stress model's 1,140 ms
average Normal transaction capacity. In the saved paced schedule, Matrix
settlement blocks retain 27.07–27.47% of full-block computational capacity and
33.28–33.73% of proof capacity for additional Normal transactions.

The separate eager, consensus-first simulation also completes the 12-Matrix /
300-user-transactions-per-block workload with no deadline misses or growing user
backlog. Neither scheduler implements a production worker policy or tests a real
transaction pool. A live multi-subnet load test remains a separate validation.

`capacity/` contains the compiled runtime declarations, projections, schedules,
the eager-policy simulation and independent validation results. Reproduce with:

```sh
SKIP_WASM_BUILD=1 SKIP_PALLET_REVIVE_FIXTURES=1 SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 cargo test --locked --offline -p hypertensor-runtime --features runtime-benchmarks twelve_subnet_extrinsic_weight_report -- --ignored --nocapture > pallets/network/benchmark-results/matrix-submissions-2026-12-05/capacity/runtime-weights.log 2>&1
python3 .maintain/analyze-twelve-subnet-capacity.py pallets/network/benchmark-results/matrix-submissions-2026-12-05/capacity
```

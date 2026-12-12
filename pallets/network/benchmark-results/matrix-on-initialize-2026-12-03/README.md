**Historical reservation snapshot:** this campaign predates the mechanism-specific
slot separation. Its measured execution results and recorded charges describe the
source hashes in `manifest.json`; the reservation formulas below are not the new
Matrix-only weights. See the [current slot accounting](../../src/consensus/matrix/README.md#subnet-slot-resource-accounting).

The measured Matrix implementation fits 256 active nodes in a single assigned
subnet's `on_initialize` slot in this campaign. The conservative measured cost is
331.241 ms of reference time and 2.214 MiB of estimated proof: **33.12% and 13.84%
of the Network hook budgets**, respectively. With the runtime ceiling raised to
256, the existing reservation formula charges **800.735 ms and 9.129 MiB** for a
slot with empty maintenance queues: **80.07% and 57.05% of those budgets**.

The checkout's production ceiling and default remain 64. This is capacity
research against the working tree on 2026-12-03, including its existing uncommitted
Matrix scoring changes. Production source and installed weights were not changed.

| Budget | Reference time | Proof size |
| --- | ---: | ---: |
| Entire block | 2,000 ms = 2,000,000,000,000 reference-time units | 32 MiB = 33,554,432 bytes |
| Network `MaximumHooksWeight` | 1,000 ms = 1,000,000,000,000 units | 16 MiB = 16,777,216 bytes |
| Normal extrinsic class maximum | 1,500 ms | 24 MiB |

These values come from [the runtime block limit](../../../../runtime/src/lib.rs)
and [the runtime Network configuration](../../../../runtime/src/configs/common.rs).
The Network hook constructs its own `WeightMeter` with the 50% limit in
[lib.rs](../../src/lib.rs). Time and proof are independent limits; neither can
borrow unused capacity from the other. One millisecond is 1,000,000,000 reference-time
units. The 6-second target block interval is not the configured weight denominator.

FRAME's `with_sensible_defaults` also assumes 10% *average* initialization when
deriving maximum individual extrinsic weights. That assumption does not cap the
Network hook at 200 ms. The pinned SDK documents this distinction in
`substrate/frame/system/src/limits.rs`, at `with_sensible_defaults` and
`avg_block_initialization`. The normal class allowance overlaps with the total
block allowance; it is not added to the Network allowance.

The block builder charges the hook's returned weight. Matrix currently uses a
provisional reservation in [matrix/mod.rs](../../src/consensus/matrix/mod.rs),
which combines a fixed 450 ms allowance, database costs, lifecycle reads, and
shared financial/election weights evaluated at the runtime Matrix ceiling.
It does not use measured Matrix weights or the particular subnet's live node
count to determine this reservation.

| Configured Matrix ceiling | Hook charge, empty maintenance queues | % hook time / % full-block time | Charged proof | % hook proof / % full-block proof |
| --- | ---: | ---: | ---: | ---: |
| 64 | 572.593366 ms | 57.26% / 28.63% | 4,754,470 bytes = 4.534216 MiB | 28.34% / 14.17% |
| 256 | 800.734835 ms | 80.07% / 40.04% | 9,571,942 bytes = 9.128515 MiB | 57.05% / 28.53% |

The booked time increases by 228.141469 ms, or 39.84%. Booked proof increases by
4,817,472 bytes, or 101.33%. At 256, 199.265165 ms and 6.871485 MiB remain inside
the hook budget. Before empty-queue maintenance, the mandatory reservation is
798.471882 ms and 9,225,594 bytes. Optional node cleanup, registration work, and
stake swaps may consume more of the hook's remaining budget; they have separate
admission checks. A busy hook can therefore approach the full 1,000 ms / 16 MiB.

One subnet is selected by its reverse slot assignment. These are per-slot block
costs, with settlement of the previous round and opening of the next snapshot.
They are not divided across the 20-block epoch or multiplied by all physical
subnets in the same slot.

The fresh benchmark comparison is:

| Active nodes | Conservative measured time including database charges | % hook time / % full-block time | Conservative estimated proof | % hook proof / % full-block proof |
| --- | ---: | ---: | ---: | ---: |
| 64 | 66.257203 ms | 6.63% / 3.31% | 526,392 bytes = 0.502007 MiB | 3.14% / 1.57% |
| 256 | 331.240866 ms | 33.12% / 16.56% | 2,321,915 bytes = 2.214351 MiB | 13.84% / 6.92% |

The tested peak increases by 264.983663 ms, approximately 5.00 times the 64-node
peak. The limiting scenario changes: 64 nodes peaks in the reputation-loss-cap
hook; 256 peaks in the dense, closely agreeing score hook. These are observed
maxima over the scenarios and samples, not a fitted complexity law.

For the 256-node limiting full-hook sample, execution took 148.115866 ms. It
accessed 3,153 unique storage reads and 1,043 unique writes. Adding the runtime's
RocksDB charges, 0.025 ms per read and 0.1 ms per write, gives:

```text
148.115866 + 3,153 * 0.025 + 1,043 * 0.1 = 331.240866 ms
```

The direct full-hook estimated proof is 2,289,287 bytes, with 1,652,222 bytes
recorded. The table takes the maximum of the full-hook probes and all standalone
settlement/opening stress cases. Standalone cases receive the existing research
allowance of 1 ms / 32 KiB for surrounding selectors, producing the slightly
larger 2,321,915-byte proof envelope. Estimated proof is used for the budget
comparison; recorded proof alone is not treated as the weight bound.

All tests and measurements used the current scoring code. An isolated copy lifted
only the runtime Matrix ceiling to 256 and added research probes. The same
optimized research Wasm measured both populations, so the 64-node timings use
the candidate runtime's 256-node encoding ceiling and reservation formula. The
production 64-node charge is independently calculated from current weights and
checked with the ordinary runtime test. Ceiling-only reservation arithmetic is
negligible compared with the measured settlement and storage work.

The campaign used compiled optimized Wasm, benchmark CLI 60.0.0, Rust 1.93.0,
proof recording, and verification enabled on an Intel i7-11800H host under WSL2.
Each of 15 scenarios ran at both sizes with two equivalent component endpoints
(`2*n`, `2*n+1`) and 20 repetitions per endpoint: **1,200 timing samples and 60
storage samples**. No builds or native tests overlapped the timed runs.

The existing scenarios cover opening, ordinary and loaded commit/reveal calls,
dense settlement, reputation loss caps, failed credits, promotions, sparse
voting stake, and no scores. Four additional probes call the real
`Network::on_initialize`: full-width random scores, closely agreeing full-width
scores, those close scores with failed credits, and reputation loss caps. Close
scores exercise the extra quadratic-accuracy division for every comparable
matrix entry. Financial fixtures include funded validator delegate pools,
beneficiaries, and large reachable allocation maps. Full-hook maintenance
queues are empty. Policies use current defaults except the explicitly forced
stress conditions. This does not exhaust every governance parameter combination
or measure a complete multi-pallet block import.

The 256-node research runtime passed its integrity check and both existing
signed Matrix capacity tests, extended to a 256-node roster. The tests exercise
Executive admission, nonce updates, rollback of rejected calls, settlement, and
the next round, and assert the exact 800,734,835,000 / 9,571,942 returned hook
weight. Signed submissions still book about 29.746 ms each under the current
provisional dispatch weight. With the entire Network hook budget reserved,
33 commits or reveals fit and the next is rejected. A single 256-node subnet
needs an average of 25.6 submissions per block across the default 10-block
commit and 10-block reveal phases. Concurrent subnet traffic and other pallets
share the remaining capacity; the hook result is not a full-network throughput
certification. The fixed dispatch weights cannot accommodate all 16 subnets
submitting complete 256-node matrices every epoch.

To enable 256, raise `NetworkMaxMatrixSubnetNodesUpperBound` in the runtime and
raise the operational `MaxMatrixSubnetNodes` value (or its default for a new
network). The current setter rejects 256 because the hard ceiling is 64. Raising
only the operational default cannot bypass that check. Retain a validated
256-node weight reservation and capacity checks as part of that change; the
per-size generated files here are research output, not replacements for
`pallets/network/src/weights.rs`.

Evidence is retained in [measurements.csv](measurements.csv),
[summary.json](summary.json), [charged.csv](charged.csv),
[runtime-256.log](runtime-256.log),
[runtime-64-restore.log](runtime-64-restore.log), and the `n-64` / `n-256` raw results, CLI logs,
and generated research weights. [manifest.json](manifest.json) records every
source hash, runtime hash, CLI hash, and sample count.
[original-working-tree.diff](original-working-tree.diff) captures the preexisting
changes against the recorded commit; [research.patch](research.patch) contains
the isolated research additions. The measured Wasm is retained at the temporary
path in the manifest. [analyze.py](analyze.py) reproduces the measurement tables;
[charged.py](charged.py) independently evaluates the current reservation weights.
The ordinary runtime was rebuilt with its 64-node ceiling; both Matrix runtime
tests passed and confirmed the 572,593,365,944 / 4,754,470 baseline hook charge.
All original source hashes remained unchanged, and both analysis scripts
reproduced their saved results.

To reproduce the build, copy the recorded source state to a separate checkout,
apply `research.patch`, and run the following with an absolute scratch directory
and the pinned-SDK node binary. Exact measured invocations are in each
`n-*/commands.jsonl`.

```sh
WASM_BUILD_TYPE=release \
SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 \
SKIP_PALLET_REVIVE_FIXTURES=1 \
cargo build --locked --offline -p hypertensor-runtime --features runtime-benchmarks

# Copy the resulting compact.compressed.wasm to "$MATRIX_RESULTS/runtime.wasm".
python3 .maintain/benchmark-matrix-capacity.py "$MATRIX_RESULTS" \
  --node "$MATRIX_BENCH_NODE" --sizes 64,256 --repeat 20 \
  --methods capacity_matrix_open,capacity_matrix_commit,capacity_matrix_reveal,capacity_matrix_commit_loaded,capacity_matrix_reveal_loaded,capacity_matrix_slot,capacity_matrix_reputation_cap,capacity_matrix_failed_credits,capacity_matrix_promotions,capacity_matrix_sparse_stake,capacity_matrix_no_scores,capacity_matrix_hook_dense,capacity_matrix_hook_close,capacity_matrix_hook_close_failed,capacity_matrix_hook_reputation_cap
```

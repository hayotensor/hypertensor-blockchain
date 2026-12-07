# Independent subnet-slot weights — 2026-12-03

`on_initialize` selects one subnet mechanism through
[the slot dispatcher](../../src/utilities/slot.rs). [Matrix](../../src/consensus/matrix/slot.rs)
reserves settlement and its next snapshot; [Attestation](../../src/consensus/attestation/slot.rs)
reserves settlement and proposer election. Matrix no longer imports Attestation's
settlement/election weights or charges its historical-submission selectors. Each
mechanism has its own runtime integrity check. Shared physical cleanup, registration
and burn maintenance run afterward against the remaining allowance.

The Matrix default and runtime upper bound remain **64**. This change separates
resource accounting; it does not alter the scoring algorithm.

## Charged weight and runtime limits

The runtime allows **2,000 ms / 32 MiB per block**. Network's `MaximumHooksWeight`
is **1,000 ms / 16 MiB**, or 50% in each dimension. Reference time and proof space
are independent limits. The target six-second block interval is not this denominator.

| 64-node Matrix slot, empty maintenance queues | Before separation | After separation |
| --- | ---: | ---: |
| Returned reference-time weight | 572,593,365,944 | 523,751,385,484 |
| Equivalent reference time | 572.593366 ms | 523.751385 ms |
| Share of Network hook time | 57.2593% | **52.3751%** |
| Share of entire block time | 28.6297% | **26.1876%** |
| Returned proof weight | 4,754,470 bytes | 4,712,727 bytes |
| Share of Network hook proof | 28.3388% | **28.0900%** |
| Share of entire block proof | 14.1694% | **14.0450%** |

The reduction in charged time is 48.841980 ms, or 8.53%. The previous values are
recorded in the [earlier campaign](../matrix-on-initialize-2026-12-03/README.md).
The new values come from `matrix_current_signed_block_capacity` in
[runtime-tests.log](runtime-tests.log), using the actual production runtime
configuration. Pending cleanup, registration work and stake swaps can consume
additional budget; the figures above assume empty maintenance queues.

Matrix's independent reservations are deliberately provisional:

| Mandatory component at the 64-node runtime ceiling | Execution allowance | Database allowance | Total reference time | Proof allowance |
| --- | ---: | ---: | ---: | ---: |
| Settlement | 400 ms | 832 reads, 416 writes | 462.4 ms | 3,226,368 bytes |
| Round opening | 50 ms | 320 reads, 8 writes | 58.8 ms | 1,114,112 bytes |
| Combined | 450 ms | 1,152 reads, 424 writes | 521.2 ms | 4,340,480 bytes |

Common selectors and empty maintenance account for the rest of the returned hook
weight. Each reservation uses the runtime Matrix ceiling, rather than a subnet's
live node count. A direct opening request pays only for opening and its selector.
These allowances retain substantial margin over measurements; they are not
generated regression coefficients. Raising the ceiling requires validation at
the proposed bound.

## Compiled-Wasm validation

Nine cases ran at 64 nodes with two equivalent component endpoints (128 and 129)
and 20 repetitions each: **360 timing samples and 18 storage samples**, with
verification and proof recording enabled. Four cases call the actual hook:
dense scores, closely agreeing scores, failed credits and reputation caps. The
other cases cover opening, dense settlement plus opening, promotions, sparse
voting stake and no scores. Builds and native tests finished before timing began.

The heaviest full-hook sample was `matrix_slot_close_scores`:

```text
13.893465 ms execution + 849 reads × 0.025 ms + 275 writes × 0.1 ms
= 62.618465 ms = 6.26185% of Network hook time = 3.13092% of block time
```

The largest full-hook estimated proof was **493,740 bytes**, or **2.94292%** of
hook proof and **1.47146%** of block proof. Opening alone peaked at 14.594849 ms
including database charges, with 392,129 bytes of estimated proof. Both independent
reservations cover the measured cases. These are observed samples, not a proof
of the worst possible policy configuration or a complete multi-pallet block-import
benchmark. Timing differences from earlier campaigns should not be interpreted
as a scoring speedup from this refactor.

[measurements.csv](measurements.csv) and [summary.json](summary.json) contain the
per-case results. [results.json](results.json), [run.log](run.log) and
[weights.rs](weights.rs) retain raw measurements and generated research output.
The partial generated file is not installed as production weights.
[command.json](command.json) records the exact CLI invocation;
[manifest.json](manifest.json) records source, optimized-Wasm and node hashes.
Run `python3 pallets/network/benchmark-results/matrix-slot-separation-2026-12-03/analyze.py`
to reproduce the measurement tables.

## Behavioral validation

The [pallet suite](pallet-tests.log) passed **1,399 tests**, with one existing
opt-in research report ignored. The [runtime suite](runtime-tests.log) passed
**87 tests**. Coverage includes exact-budget completion, time/proof shortfalls
without partial settlement, foreign Attestation counters on Matrix, direct
Matrix opening, promotions, cancellation, reward failures, runtime integrity
and signed transaction admission.

```sh
SKIP_PALLET_REVIVE_FIXTURES=1 SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 \
cargo test --locked --offline -p pallet-network --features runtime-benchmarks

WASM_BUILD_TYPE=release SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 \
SKIP_PALLET_REVIVE_FIXTURES=1 \
cargo test --locked --offline -p hypertensor-runtime --features runtime-benchmarks --lib -- --nocapture
```

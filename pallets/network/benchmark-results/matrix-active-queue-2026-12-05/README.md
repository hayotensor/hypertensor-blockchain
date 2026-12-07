# Matrix slot audit and active/full-queue capacity — 2026-12-05

The reviewed implementation already separates Matrix and Attestation slot execution
and reservations. No production consensus or weight changes were needed. This
campaign adds the previously missing Matrix full-registration-queue probes.

## Separation audit

- `Network::on_initialize` resolves the assigned subnet and calls
  `run_assigned_subnet_slot` in `src/utilities/slot.rs`. That dispatcher reads
  `consensus_mechanism` and selects exactly one handler.
- `src/consensus/matrix/slot.rs` reserves Matrix settlement and next-round opening.
  It does not compose Attestation's `emission_step`, `elect_validator`, historical
  submission selectors, or Attestation failure-enqueue reservation.
- `src/consensus/attestation/slot.rs` owns Attestation settlement/election admission.
  Runtime integrity checks each mechanism independently; it does not sum them.
- Shared policy/stake snapshots, reward credit helpers, lifecycle selectors,
  physical cleanup, registration queue and burn maintenance are intentional common
  work. Matrix's internal helper meters are not added again to its outer reserved
  hook charge. Shared optional maintenance runs once after the selected mechanism.
- `emission_step_queue` is a shared maintenance benchmark despite its historical
  name and Attestation setup fixture. Its measured block only runs queue admission
  and burn updates. It does not measure Attestation settlement or election.
- Matrix fixture setup lives in `src/benchmarking/matrix.rs`; distinct
  `matrix_slot_*` benchmarks measure the complete hook. Generic funded registration
  setup is outside timing. The new full-queue fixture does not use Attestation
  election policies or proposal queue actions.
- Production source hashes match the previous `matrix-slot-separation-2026-12-03`
  manifest. Only benchmark fixtures and test configuration changed for this report.

## Interpretation

The production Matrix ceiling remains **64**. The requested 128/256 populations
are research scenarios, not enabled production capacities. Measurements use an
isolated source copy with a 256-node Matrix ceiling. Returned-charge reports use
the actual hook with each indicated ceiling (64, 128, 256), production RocksDB
costs, and the same generated weight implementation.

Matrix reserves against its runtime ceiling rather than the live population.
Consequently a 128-node subnet on a runtime configured for 256 pays the 256-ceiling
reservation. The charge table with a 128 ceiling instead describes configuring
that ceiling to 128. Measured execution and reserved block weight are different
quantities; neither table should be substituted for the other.

Version 1 has every admitted node Active, every Active node supplying a dense
revealed score row, and no queued nodes. Version 2 adds the maximum **64** registered
queued nodes, each with maximum node metadata. The admitted capacity is full, so
all 64 remain queued. Both settle the preceding round and open the next snapshot.
Pending removals and stake swaps are empty. This is one assigned subnet slot,
not all subnet slots added together or an epoch average. Commit/reveal extrinsics
on other blocks and other pallets' work are outside these percentages.

Each version covers dense random scores, closely agreeing scores, failed reward
credits, and reputation caps. The ordinary close-score case exercises quadratic
accuracy arithmetic with successful rewards; the failure case stresses durable
credit records. Verification checks accepted settlement, a complete next roster,
and preservation of the full queue without an Attestation election.

Denominators from the runtime:

| Budget | Reference time | Proof size |
| --- | ---: | ---: |
| Full block | 2,000 ms | 32 MiB |
| Network `MaximumHooksWeight` | 1,000 ms | 16 MiB |

Time and proof are independent limits. The six-second target block interval is
not the weight denominator. Timed costs include maximum observed execution plus
RocksDB reads at 0.025 ms and writes at 0.1 ms. Proof comparisons use generated
estimated proof, not just recorded proof. These are observed stress samples,
not a guarantee covering every possible network state.

## Returned hook charges

These are actual `on_initialize` return values from `charges.log`, including
the common selectors and optional queue/burn maintenance. The 64-node empty-queue
control exactly reproduces the prior production-runtime test's 523,751,385,484
reference-time units and 4,712,727 proof bytes.

| Active / Matrix ceiling | Queued | Charged time | Full-block time | Hook time | Charged proof bytes | Full-block proof | Hook proof |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 0 | 587.751385 ms | 29.3876% | 58.7751% | 7,054,359 | 21.0236% | 42.0473% |
| 256 | 0 | 715.751385 ms | 35.7876% | 71.5751% | 12,229,143 | 36.4457% | 72.8914% |
| 128 | 64 | 609.715670 ms | 30.4858% | 60.9716% | 8,548,404 | 25.4762% | 50.9525% |
| 256 | 64 | 737.715670 ms | 36.8858% | 73.7716% | 13,723,188 | 40.8983% | 81.7966% |

At either ceiling, the full queue adds 21.964285 ms and 1,494,045 charged proof
bytes. The reservation covers shared queue admission work even though a full
admitted roster cannot admit these queued nodes in this slot. No Attestation
settlement or election is included in that increment.

## Compiled-Wasm measurements

All 640 timing samples and 32 storage samples completed with verification enabled.
The table takes the maximum time and maximum estimated proof independently across
the four tested cases for each population/queue combination. These measured costs
are below the returned reservations in both dimensions.

| Active | Queued | Maximum execution + DB cost | Full-block time | Hook time | Maximum estimated proof bytes | Full-block proof | Hook proof |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 128 | 0 | 134.251947 ms | 6.7126% | 13.4252% | 928,420 | 2.7669% | 5.5338% |
| 256 | 0 | 310.078457 ms | 15.5039% | 31.0078% | 2,289,287 | 6.8226% | 13.6452% |
| 128 | 64 | 139.006697 ms | 6.9503% | 13.9007% | 935,270 | 2.7873% | 5.5746% |
| 256 | 64 | 282.876260 ms | 14.1438% | 28.2876% | 2,300,709 | 6.8566% | 13.7133% |

The closely agreeing score case is the time maximum in all four groups. The
lower observed 256-node queued time reflects sample/host variation, not a queue
speedup. This campaign does not recalibrate the provisional production weights.
The block builder charges the returned-weight table above, not this timing table.

Eight benchmark fixture tests, four slot separation tests, and the six-scenario
native charge report passed. The charge report asserts successful settlement,
opening and queue preservation as applicable, and checks the finite production
hook budget. Three existing Python capacity-runner tests also passed.

See [summary.json](summary.json), [charged.csv](charged.csv), and
[measurements.csv](measurements.csv). Each population directory contains raw
JSON, CLI logs and generated research weights; `manifest.json` pins the source,
node executable and research configuration, with the Wasm hash in `runtime.sha256`.

## Reproduction and progress

The driver writes its current stage to `status.json`. It serializes tests, builds,
and timings, then restores the ordinary runtime build artifact. Raw measurements
and generated research weights are retained; partial weights are never installed.

```sh
python3 .maintain/benchmark-matrix-slots.py \
  --node /path/to/compatible/hypertensor-node \
  --scratch /tmp/new-matrix-slot-campaign \
  --output pallets/network/benchmark-results/new-matrix-slot-campaign
```

There are 640 timing samples and 32 storage samples: two populations, eight
benchmarks, two equivalent component endpoints, and 20 timing repetitions.
`charges.log` records actual returned hook weights from the opt-in native report.
On success, `charged.csv`, `measurements.csv`, and `summary.json` contain the
charged and measured percentages separately, and `status.json` says `complete`.

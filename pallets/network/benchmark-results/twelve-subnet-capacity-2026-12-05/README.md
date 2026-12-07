# Twelve-subnet transaction capacity — 2026-12-05

Historical analysis using the former provisional Matrix submission weights.
Those weights have since been replaced; see the
[submission calibration and updated projections](../matrix-submissions-2026-12-05/README.md).

128-node Matrix settlement fits the current hook allowance. Full Matrix
participation across many subnets is constrained by commit/reveal transaction
weights: four 128-node Matrix subnets alone exceed the Normal transaction limit
at the current 20-block epoch, even before settlement and ordinary user traffic.

This report extracts **declared runtime weights** and constructs transaction
schedules. It is not a network load test or a new execution-time benchmark.
No production weights, protocol parameters, or worker scheduling were changed.

## Runtime limits and transaction charges

The opt-in runtime test `twelve_subnet_extrinsic_weight_report` reads production
dispatch declarations with native signed-transaction extensions, base extrinsic
weight, and encoded-length proof charges. All modeled calls are Normal class.
The dummy signed envelopes are inspected, not submitted or signature-validated.
Amounts are one TENSOR; nonce is 1,000,000; optional consensus arguments are empty
except for the separate 4 KiB attestation example. Reveal rows contain 127 peers,
and proposals contain 128 nodes.

| Limit | Reference time | Proof size |
| --- | ---: | ---: |
| Full block | 2,000 ms | 32 MiB |
| Normal transactions | 1,500 ms | 24 MiB |
| Network MaximumHooksWeight | 1,000 ms | 16 MiB |

Normal encoded transaction length is also limited to 3.75 MiB per block. Blocks
target six seconds; network epochs contain 20 blocks, approximately two minutes.
Reference-time milliseconds below are **weight units**, not measured wall time.
Proof size is the accounted storage-proof budget, not database size or the
encoded transaction length. Time and proof are independent constraints; do not
add their percentages. Database-access time is included in reference time.

| Extrinsic | Charged time, ms | Charged proof, bytes | Encoded bytes |
| --- | ---: | ---: | ---: |
| Native transfer_keep_alive | 0.759838 | 12,417 | 149 |
| Add node stake | 2.345407 | 33,579 | 132 |
| Add subnet delegate stake | 2.991757 | 30,736 | 144 |
| Add validator delegate stake | 2.329165 | 21,203 | 144 |
| Matrix commit | 29.745787 | 139,899 | 152 |
| Matrix reveal, 127 scores | 29.745787 | 142,441 | 2,694 |
| Attestation proposal, 128 scores | 67.434748 | 1,806,837 | 2,678 |
| Attest, no optional data | 2.273162 | 112,687 | 117 |
| Attest, 4 KiB optional data | 2.273162 | 116,785 | 4,215 |

The Matrix call weights are still provisional fixed declarations. Including
database charges, the call itself books 29.15 ms; transaction overhead brings
that to 29.745787 ms. Identical commit/reveal declarations do not establish
identical actual execution costs. A fee waiver does not waive block weight.

## Workload assumptions

- Twelve subnets, each with 128 active participating nodes. Attestation's larger
  supported cap is not used in this comparison.
- Matrix submits 128 commits and 128 reveals per epoch, in separate ten-block
  windows. Attestation submits one proposal and 127 attestations per epoch;
  the proposer is already counted as an attestor.
- User traffic is 90% native transfers, 5% subnet delegation and 5% validator
  delegation. 3,000 users making one transaction per minute generate 50 TPS,
  or 300 transactions per six-second block. One transaction per ten minutes
  instead generates 30 per block. User count alone does not determine demand.
- The main stress model reserves 40% of **both** full-block weight dimensions
  for each Matrix settlement, and 20% of both for each Attestation settlement.
  These percentages are modeling assumptions based on the question, not new
  measurements or universal upper bounds for these hooks.
- Slots 4–15 contain the twelve subnet settlements; Matrix slots are evenly
  interleaved. Slots 0–3 conservatively reserve the entire Network hook allowance.
  Slots 16–19 have no occupied subnet settlement in this model.
- Every block additionally reserves 100 ms and 1 MiB proof for base block,
  other runtime hooks and inherents, plus 1 KiB encoded length. This is an
  explicit allowance, not a measured bound for every possible runtime workload.
- Contracts, unusually heavy governance/scheduler work, retries, failed
  extrinsics and unusually expensive maintenance are not included. Subnet
  removals or other maintenance can change hook costs.

Only the subnet assigned to a block settles there. Transactions from all other
subnets and users can compete for the same remaining Normal transaction budget.
These consensus calls have no separate reserved dispatch-class allowance.

## Capacity before adding transactions

For each dimension, available Normal capacity is:

`min(Normal limit, full-block limit - settlement - other-runtime reserve)`.

| Block assumption | Normal time available | Normal proof available | Transfers alone | Matrix calls alone | Attestations alone |
| --- | ---: | ---: | ---: | ---: | ---: |
| Matrix settlement at 40% | 1,100 ms | 18.2 MiB | 1,447 | 36 | 169 |
| Attestation settlement at 20% | 1,500 ms | 24 MiB | 1,974 | 50 | 223 |
| Current 128-node Matrix + 64 queued hook charge | 1,290.284 ms | 22.848 MiB | 1,698 | 43 | 212 |

The counts are alternatives: each assumes only that transaction type occupies
the remaining space. They cannot be added together. Time limits transfers and
Matrix submissions in these examples; proof size limits attestations.

The current full-queue Matrix hook charge from the earlier capacity report is
609.715670399 ms and 8,548,404 proof bytes: **30.49% of full-block time and 25.48%
of full-block proof**, rather than 40% of each. The main model intentionally
retains the question's larger 40% assumption. See
[the cap report](../matrix-cap-128-2026-12-05/README.md) and
[the active/queue report](../matrix-active-queue-2026-12-05/README.md).

## Twelve-subnet scenarios

The following includes 300 ordinary user transactions in every block, plus full
consensus participation. Demand and spare time are averaged across the entire
20-block epoch, including global-maintenance and unoccupied slots. They are not
the transaction capacity of each individual settlement block.

| Matrix / Attestation subnets | Consensus + user time demand per block | Average time available to Normal calls | Average spare time | Assessment |
| --- | ---: | ---: | ---: | --- |
| 0 / 12 | 498.65 ms | 1,380 ms | 881.35 ms | A complete paced schedule fits |
| 1 / 11 | 861.59 ms | 1,360 ms | 498.41 ms | A complete paced schedule fits |
| 2 / 10 | 1,224.53 ms | 1,340 ms | 115.47 ms | Fits with pacing; some blocks nearly full |
| 3 / 9 | 1,587.47 ms | 1,320 ms | −267.47 ms | Cannot sustain this demand |
| 6 / 6 | 2,676.28 ms | 1,260 ms | −1,416.28 ms | Cannot sustain this demand |
| 12 / 0 | 4,853.92 ms | 1,140 ms | −3,713.92 ms | Cannot sustain this demand |

Successful schedules also satisfy proof and encoded-length constraints in every
block. A positive average time margin by itself does not establish feasibility.
Even the 2 / 10 schedule has approximately 1.17 ms of Normal time left in each
of its four unoccupied subnet-slot blocks; work is deliberately shifted there.

At lighter usage, 2 Matrix / 10 Attestation with 30 user transactions per block
requires 968.05 ms on average, leaving 371.95 ms under this stress model. A
complete paced schedule fits. Three Matrix / nine Attestation with that lighter
user load requires 1,330.99 ms, slightly exceeding the 1,320 ms average stress
budget.

## Concrete Matrix settlement block

The saved `paced-m2-users300-stress.json` is one complete feasible periodic
schedule. In its first Matrix settlement block, it includes:

| Work | Charged time |
| --- | ---: |
| Matrix settlement reservation | 800.00 ms |
| Other-runtime reservation | 100.00 ms |
| 5 Matrix commits + 9 Matrix reveals | 416.44 ms |
| 44 attestations for other subnets | 100.02 ms |
| 270 transfers | 205.16 ms |
| 15 subnet + 15 validator delegations | 79.81 ms |
| Total | 1,701.43 ms |
| Remaining capacity for additional Normal calls | **298.57 ms** |

That leaves **14.93% of full-block time and 23.88% of full-block proof**
(7.64 MiB) available to additional Normal calls. Both must fit. The other Matrix
settlement block has the same time margin. In this particular schedule,
Attestation settlement blocks have only 16.15–18.42 ms of Normal time left,
although 5.58–5.64 MiB proof remains. This reflects where consensus traffic was
placed, not a claim that Attestation settlement itself costs more than Matrix.

The approximately 299 ms margin in one block is not a sustainable allowance for
that much extra traffic in every block; the epoch-wide average is only 115 ms.
The scheduling model does not implement an off-chain submission policy or
guarantee that a real transaction pool will construct these blocks.

## Submission bottleneck and bursts

Each fully participating Matrix subnet requires 256 transactions and
7,614.92 ms of Normal time per epoch: an average of 380.75 ms per block.
Attestation at 128 nodes requires 356.13 ms per epoch, or 17.81 ms per block.

**Four Matrix subnets alone require 1,522.98 ms per block**, already exceeding
the 1,500 ms Normal limit before any hooks, Attestation traffic or ordinary
users. This conclusion does not depend on the assumed 40% settlement charge.
Twelve Matrix subnets require 3,072 consensus transactions per 20 blocks. At
most 50 of these currently declared transactions fit in a Normal allowance even
without hooks: at most 1,000 per 20 blocks. The stress model reduces the
Matrix-only limit further to 752 per epoch before any user transactions.

A burst of 128 reveals needs at least four Matrix-settlement blocks at the
stress-model capacity of 36 reveals per block, even with no other transactions.
Workers need to use their whole phase window. Two Attestation subnets each
sending all 127 attestations together also exceed the proof space in one such
Matrix block, despite their much smaller time charge.

The separate eager/consensus-first simulation in `simulation.csv` shows why
averages are insufficient: with 2 Matrix / 10 Attestation and 300 user calls per
block, that particular submission/packing policy accumulates a user backlog,
whereas the paced schedule fits. This is a policy comparison, not proof that
the workload is inherently infeasible or a prediction of real mempool latency.
An overloaded simulation continues to model reveal demand even after a commit
deadline is missed; such rows are demand probes, not valid-chain simulations.
Partial Matrix participation is allowed, so missed full-participation targets
do not by themselves imply that chain block production stops.

## Sensitivity to the current Matrix hook charge

Replacing only the 40% Matrix reservation with its current 128 + 64 full-hook
charge adds approximately 190.28 ms to each Matrix settlement block. The
four-Matrix transaction-only bottleneck remains unchanged.

For 3 Matrix / 9 Attestation, the average Normal time allowance becomes
1,348.54 ms. Consensus alone needs 1,302.50 ms, leaving about 46.05 ms per block
for users before integer packing and phase constraints. This cannot support
300 user transactions per block. A complete schedule was found with no ordinary
users. No schedule was found by this heuristic for 30 users per block; failure
to find one is not a proof of infeasibility.

## Validation, reproduction and recommended follow-up

The runtime declaration-report test passed. Nine successful periodic plans were
independently checked for exact call counts, commit/reveal and attestation
windows, per-block costs, Normal limits, full-block reservations and encoded
length. The manifest records source hashes. Failed heuristic searches are saved
with `found: false` and are not counted as successful plans.

```sh
SKIP_WASM_BUILD=1 SKIP_PALLET_REVIVE_FIXTURES=1 SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 cargo test --locked --offline -p hypertensor-runtime --features runtime-benchmarks twelve_subnet_extrinsic_weight_report -- --ignored --nocapture > pallets/network/benchmark-results/twelve-subnet-capacity-2026-12-05/runtime-weights.log 2>&1
python3 .maintain/analyze-twelve-subnet-capacity.py pallets/network/benchmark-results/twelve-subnet-capacity-2026-12-05
```

`calls.csv` contains the extracted charges. `projections.csv` contains average
demand; its `matrix_slot_time_left_ms` and `attestation_slot_time_left_ms` columns
subtract uniform average demand from the respective slot budget and **are not
the results of a feasible schedule**. The `paced-*.json` files contain concrete
per-block assignments. `simulation.csv` contains the separate eager-policy
experiment. `summary.json` collects all accounting outputs.

Before treating twelve fully participating Matrix subnets as supported, replace
provisional Matrix commit/reveal declarations with independently benchmarked
worst-case weights for both time and proof, then recalculate capacity. Do not
lower declarations merely to make a target workload fit. If the required
transaction demand still exceeds capacity, consider longer network epochs,
protocol changes that reduce submission cost, or fewer simultaneously full
Matrix subnets. Paced workers help with bursts but cannot fix an average deficit.
Finally, run a multi-subnet node load test to validate submission timing,
transaction-pool behavior, block production and deadline completion.

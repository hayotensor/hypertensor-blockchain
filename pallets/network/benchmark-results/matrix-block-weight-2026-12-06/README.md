# Matrix block weight at 128 active nodes — 2026-12-06

The current runtime charges **29.3547% of the full block's reference-time budget**
and **20.2083% of its proof-size budget** for one 128-node Matrix settlement and
next-round opening, including the complete Network hook with empty optional
maintenance work. The largest fresh tested execution cost plus production database
allowances is **6.0763%**, with **2.6247%** estimated proof usage.

These answer different questions: the first is the weight actually booked against
block capacity; the second is measured benchmark evidence. This campaign updates
benchmark/reporting code and tests, with no changes to consensus algorithms,
production node limits, or installed weight reservations.

## Current charged weight

The production admission cap and encoding/weight ceiling are both 128. Every node
is Active, with 128 distinct validator identities and 127 scored peers per row.
There are no queued nodes or election-slot entries. Settlement and opening occur
once per subnet epoch of 20 blocks, at the assigned subnet slot.

| Resource | Complete hook charge | Full-block limit | Full-block usage | Network hook usage |
| --- | ---: | ---: | ---: | ---: |
| Reference time | 587,093,002,975 units = 587.093003 ms | 2,000 ms | **29.3547%** | 58.7093% |
| Proof | 6,780,791 bytes | 33,554,432 bytes (32 MiB) | **20.2083%** | 40.4167% |

The runtime independently checks both dimensions. Do not add their percentages.
The six-second target block interval is not the reference-time denominator.
Network's hook budget is half the full-block budget in both dimensions.

All four funded pallet charge fixtures return exactly the same weight. The actual
runtime's signed-transaction/settlement test independently reproduces it. These
charges include shared selectors, Matrix settlement, the next snapshot, empty
admitted-removal cleanup selection, burn maintenance and empty stake-swap selection.
Optional populated removal/swap work, other pallets and extrinsics can add weight.

The Matrix slot still reserves 400 ms for settlement and 50 ms for opening, plus
separate database/proof allowances at the runtime ceiling. Faster scoring does not
automatically lower those reservations. They remain comfortably above every sample
here; this campaign does not establish an exhaustive replacement weight envelope.

The historical [2026-12-03 report](../matrix-on-initialize-2026-12-03/README.md)
contains a 40.04% full-block charge with a **256-node runtime ceiling**. Reservation
selection follows the configured ceiling, so live population alone is insufficient
to compare old percentages. This campaign measures the current 128-node ceiling;
it is not a paired before/after experiment against that historical runtime.

## Fresh compiled-Wasm benchmarks

Two independent timing runs use the freshly rebuilt, optimized benchmark Wasm
from the current working tree, with the production ceiling unchanged. Each of
four complete `on_initialize` cases uses two equivalent component values, 256 and
257, both selecting 128 nodes, and 20 repetitions per component. All **320 timing
samples and 16 storage samples** complete with verification and proof recording
on. There is no global linear fit across different population sizes.

| Complete hook case | Pooled execution median (ms) | Largest execution + DB cost (ms) | Full-block reference time |
| --- | ---: | ---: | ---: |
| Dense random scores | 15.988060 | 101.524951 | 5.0762% |
| Closely agreeing full-width scores | 21.891184 | 121.526843 | 6.0763% |
| Failed reward credits | 23.757911 | 99.750509 | 4.9875% |
| Reputation loss cap | 20.059100 | 120.822561 | 6.0411% |

All four cases have a generated estimated proof allowance of **880,692 bytes**
(2.6247% of the block), compared with 560,427 recorded proof bytes. Reporting uses
the estimated allowance, not only the recorded proof.

The largest inclusive sample is 31.976843 ms execution plus 1,462 unique reads at
0.025 ms and 530 unique writes at 0.1 ms: **121.526843 ms**. Raw execution timing
alone would understate the resource-weight comparison. The measurements are
specific to the recorded Intel i7-11800H host under WSL2 and the tested states.

Fixtures include the maximum immunity snapshot, funded reward pools and delegate
beneficiaries, populated validator allocation maps bounded by total network
capacity, dense full-width score rows, and the next snapshot. Close scores exercise
the accuracy division; failed credits persist 128 pending reward records; the
reputation case exercises gains, service penalties and the total-loss cap. Optional
removal and stake-swap workloads are empty. Verification checks settlement, reward
results, next-round membership/hash and absence of Matrix queues/election slots.

## Commit/reveal transactions and whole-round accounting

The hook percentages above exclude signed submissions. Current declared signed
weights include installed submission weights, the existing immunity allowance,
signed extensions, base-extrinsic weight and encoded length in the proof charge.

| Work | Reference time (ms) | Full-block reference time | Declared proof bytes |
| --- | ---: | ---: | ---: |
| One commit | 2.715078 | 0.1358% | 27,595 |
| One reveal with 127 scores | 2.805920 | 0.1403% | 30,889 |
| 128 commits | 347.530010 | 17.3765% | 3,532,160 |
| 128 reveals | 359.157734 | 17.9579% | 3,953,792 |

The runtime Executive successfully admits each entire 128-call batch separately,
even while reserving the full Network hook budget plus actual initialization and
timestamp charges. The resulting blocks consume 67.4754% and 68.0568% reference
time respectively. These stress blocks reserve the full 50% Network allowance;
they are not measurements of one subnet's ordinary settlement block.
Actual encoded proof increments are 64 bytes larger per batch than multiplying
the nonce-zero examples, because compact nonce encoding grows at nonce 64.

One settlement hook plus 128 commits and 128 reveals totals **1,293.780747 ms**
of declared reference time per round: 64.6890% of one full-block budget, spread
over the round. Dividing by 20 gives **3.2345% average full-block reference time**
for that work. This is an accounting average, not a peak-block estimate; it excludes
shared baseline work in the other 19 blocks, global maintenance and other traffic.

## Benchmark updates and validation

- The slot runner now builds the actual production runtime instead of lifting its
  ceiling to 256. It reads block limits from the runtime, checks source/binary
  hashes, repeats the timing campaign and separates measured from charged costs.
- The charge report exercises all four cases at the production ceiling and
  cross-checks their charges against the actual runtime.
- Fixtures assert that Matrix neither has nor creates a queue/election population.
  The signed runtime test no longer seeds obsolete Matrix election-slot entries.
- The capacity sweep includes sparse rows; its analyzer requires sparse rows
  instead of the removed promotion scenario.

Validation: **171 Matrix-filtered pallet tests passed**, the four-case opt-in
charge report passed, **3 runtime capacity tests passed**, and the **3 existing
Python capacity-runner tests passed**. The pinned rustfmt checks and
`git diff --check` pass. The optimized benchmark runtime builds successfully.
No live-chain transactions were submitted.

[summary.json](summary.json), [measurements.csv](measurements.csv) and
[charged.csv](charged.csv) contain the exact numbers. Each run retains raw JSON,
generated research weights and CLI output. [manifest.json](manifest.json) pins
source, Wasm and benchmark-node hashes; [commands.jsonl](commands.jsonl) records
the commands. [implementation.patch](implementation.patch) isolates this task's
changes from the pre-existing working tree. Generated partial hook weights are
research artifacts and are not installed in the runtime.

Reproduce from the repository root with the pinned toolchain and a compatible
benchmark node; use a new output directory:

```sh
python3 .maintain/benchmark-matrix-slots.py \
  --node /path/to/hypertensor-node \
  --output pallets/network/benchmark-results/new-matrix-block-weight
```

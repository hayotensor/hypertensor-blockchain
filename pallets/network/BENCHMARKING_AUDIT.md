# Network pallet benchmarking audit

Date: 2026-08-30

## Matrix and Attestation benchmark coverage (2026-12-12)

Each fixture chooses its permanent mechanism in `register_subnet`. Matrix
fixtures verify immediate admission, next-epoch eligibility for active-subnet
joins, and empty Attestation queue and election indexes. The registration
benchmarks cover both mechanisms at maximum metadata size. At Matrix capacity,
one case leaves the last node unassessed so settlement gives it the unique
lowest weight. A second case checks that registration fails atomically when
every member is immune.

The six Matrix owner and collective settings calls have standard benchmarks.
Each checks storage, the event, and the existing round snapshot. A metadata
test checks that every Network call has a standard benchmark.

- Commit fixtures start with commitments only. Reveal fixtures start in the
  reveal window with all other rows present. A missing commitment, repeated
  submission, and a distinct node hotkey each exercise separate dispatch paths.
- Loaded ownership maps spread entries across every available external subnet
  before repeating one. Sparse rows generate only their two sorted neighbors.
  Slot fixtures use maximum subnet metadata and a populated resume guard.
- `matrix_slot_*` measures the complete hook. Compare default voting with
  nonlinear voting across distinct validators and with a single validator
  distributing one funded pool over the entire roster.
- `capacity_matrix_open` and `capacity_matrix_settle` isolate opening and
  settlement. The capacity report uses complete settlement-and-opening cases
  for its time and proof limits. It identifies the limiting case separately
  for each dimension. Cases include one scorer, all abstentions, no submissions,
  cancellation after resume, nonlinear voting, removal of every expired node,
  and staggered admission with protected newcomers.
  Removal cases check the pending set and reward credits before separately
  metered cleanup. A new round requires at least three surviving nodes.
- The capacity runner defaults to the shipped bound of 128 and samples 3, 8,
  16, 32, 64, 65, 96 and 128 nodes. At three nodes the staggered case has only
  its initial group. The 64 and 65 samples straddle the bootstrap identity limit.
  Use `--ceiling` during preparation for isolated experiments. Measurement
  reuses the prepared bound and verifies the Wasm checksum before launching.
  Preparation skips archived benchmark results and analysis skips the source
  checkout. Both endpoints must have equal sample counts in each run.

Attestation benchmarks prepare payloads before timing the dispatches and check
their results afterward. Queue timestamps use the immunity period frozen at
election. Shared validators receive one complete ownership and allocation map
each. The 40-case promotion test reuses a funded roster for each size and
metadata setting, then rolls back all changes between profiles. Individual
benchmarks still build independent fixtures.

Run the benchmark tests and the Matrix report checks from the repository root.

```sh
cargo test --locked -p pallet-network --features runtime-benchmarks --lib
cargo test --locked -p pallet-network --features runtime-benchmarks --lib matrix_hook_charge_report -- --ignored --nocapture
python3 -m unittest discover -s .maintain/tests -p 'test_matrix*.py'
```

The charge report checks the amount the hook reserves. Measuring elapsed time
requires a compiled Wasm benchmark run. These changes leave runtime limits and
installed weights unchanged.

The compiled Wasm verification run covered 221 case and size combinations.
It included 21 fixed cases, 24 cases at each of the eight Matrix roster sizes,
and eight additional Attestation cases. The latter covered proposals,
attestations, reputation settlement and promotion of 509 probationary nodes
on a 512-node subnet with a full queue. Each input had two timing repetitions.
At 128 nodes, the closely agreeing score rows produced 1,464 storage reads
with default voting and 1,592 with nonlinear voting across distinct validators.
The difference was one ownership lookup per validator at every tested size.
The single-validator case recorded 576 reads at 128 nodes. At the same size,
settling an abstention from every node and opening the next round required
668 reads, compared with 540 when nobody submitted. These short runs verify
the execution paths only. Timing calibration remains separate.

## Matrix registration replacement (2026-12-06)

Active Matrix registration can scan the immediately preceding result (at most
128 entries), read the current immunity snapshot, and remove one live node before
admitting its replacement. Its dispatch weight now adds a conservative 5 ms scan
allowance, 32 KiB for the snapshots plus 4 KiB per membership lookup, and `n + 4`
database reads. It also charges the existing admitted-removal model at the
512-node validator ownership bound, including deferred metadata cleanup and both
pending-removal markers. The smallest election dimension conservatively covers
Matrix's absence of election indexes. The subnet lookup selecting this surcharge
is charged for every registration; the full surcharge applies to active Matrix
registrations, including those below capacity or rejected during validation.
No new timing calibration or reduction of existing weights is claimed.
The `register_subnet_node_matrix_replacement` fixture exercises the 128-node
roster, a 512-node owner map shared by removal and registration, maximum node
metadata, and the full deferred-cleanup-queue fallback.

## Matrix node removal immunity (2026-12-06)

Matrix policy snapshots add a four-byte immunity duration. Rounds also store a
sorted set of protected u32 node IDs, at most 128 entries. Opening reads one
additional subnet policy key and derives protection while reading the existing
roster. Settlement uses this frozen set without per-node storage lookups. The
existing conservative hook reservation covers this work.

Until generated submission weights are recalibrated, commit and reveal wrappers
reserve an additional 1 ms and `6 + 4 * MaxMatrixSubnetNodesUpperBound` proof bytes
(518 bytes at 128 nodes) for the expanded snapshot. Benchmark fixtures now include
the full immunity set. The new owner setter uses the existing Matrix administrative
allowance. Subnet deletion accounts for its additional configuration-key write.

## Matrix without node classifications (2026-12-06)

Matrix now admits newcomers directly as full participants starting in the next
subnet epoch. Round opening selects all admitted, epoch-eligible nodes outside
pending removal. It no longer reads the Attestation election list or filters
scorers by classification. Shared membership records and indexes still represent
Matrix nodes as Active, including their removal bookkeeping.

`MatrixRound.nodes` contains only node and validator IDs, saving five bytes per
roster entry. Its policy removes the probation-round count and inclusion recovery
factor (20 bytes), and its reputation policy removes promotion reputation (16
bytes). Roster hashes and the independent commitment vector now use this smaller
encoding. Settlement applies the same reputation and reward rules to every node;
probation counters, promotions, and the Matrix promotion benchmark are removed.

Existing submission weights and hook reservations remain conservative. No timing
calibration or reduction of installed weights is claimed by this change. Earlier
measurements below describe their recorded revisions, including former Matrix
classification and promotion paths.

## Matrix removal lookups (2026-12-06)

Matrix submissions use the existing direct membership helper instead of merging
both pending-removal sets to check one node. Opening filters its roster once,
then intersects Active nodes with the canonical election list without fetching
and merging the removal sets a second time. Quarantine remains live between
commit and reveal; election membership and classification requirements remain.

The [removal-lookup comparison](benchmark-results/matrix-removal-lookups-2026-12-06/README.md)
refreshes the eight Matrix submission weights and compares opening/slot probes.
All measured proof sizes and unique database counts are unchanged. Each opening
path performs two fewer repeated reads. The provisional hook reservations and
Attestation weights are unchanged. Timing variation and refreshed dispatch
declarations are recorded separately in the report.

## Snapshotted Matrix roster hash (2026-12-06)

`MatrixRounds(subnet_id, subnet_epoch)` now stores a roster hash computed when the
round opens. Reveal verification reuses it, preserving the commitment tuple and
independent encoding test vector. An existing round cannot be overwritten, and
membership changes and later rounds do not alter its hash. The hash shares the
round's storage key and cleanup lifecycle.

The [roster-hash calibration](benchmark-results/matrix-roster-hash-2026-12-06/README.md)
records refreshed, separate Matrix submission weights and probes for opening,
settlement/opening, a full queue and no-score rounds. All eight submission paths
have exactly 32 additional recorded proof bytes with unchanged database counts.
Timing variation is reported separately from this deterministic storage increase.
The provisional hook reservations are unchanged.

## Matrix settlement roster lookup (2026-12-06)

After verifying strict ordering and unique IDs, settlement walks the sorted
roster and scorer map together to locate each scorer. Validator identity and Active
classification checks are preserved, including cancellation of malformed rounds.
This replaces repeated full-roster scans without changing storage layout,
database accesses, or installed resource reservations.

The [roster-search comparison](benchmark-results/matrix-roster-search-2026-12-06/README.md)
records compiled-Wasm settlement/opening measurements at 128 nodes and regression
checks for missing nodes, identity mismatches, non-active scorers, unordered or
duplicate rosters, sparse node IDs and scorer subsets. Full-population, promotion
and no-score paths are compared using the same benchmark fixtures. The forward
pass reduces roster visits, but pooled full-path execution medians were 1.29%
to 5.70% higher in this comparison; it does not establish a whole-slot speedup
or justify reducing charged weights. All measured storage counts and recorded
proof sizes were unchanged.

## Separate consensus policy snapshots (2026-12-05)

Matrix now stores a 136-byte `MatrixPolicySnapshot`, replacing the 428-byte
combined policy. Attestation retains its full policy in `AttestationPolicySnapshot`.
Each slot opens its next round through its mechanism-specific reader after
settlement. Matrix no longer reads Attestation-only reward curves, slashing,
quorum, voting controls or queue-action policy. Its three service-reputation
factors still come from the shared owner schedule. Voting transformations are
already frozen in `MatrixParameters` and are not duplicated in Matrix's policy.

Shared voting arithmetic lives in `consensus/voting.rs`; shared reward arithmetic
accepts only the two reward percentages through a small policy interface.
Attestation's policy reader no longer rechecks the mechanism for each voting
parameter, removing two selector allowances from its election wrapper.

The [policy-split report](benchmark-results/matrix-policy-split-2026-12-05/README.md)
records independent policy-read benchmarks, refreshed 128-node Matrix submission
weights and regression checks. Matrix settlement/opening reservations remain
conservative and separate; this change does not regenerate those envelopes.

## Matrix commit/reveal calibration (2026-12-05)

Matrix submissions now use their own generated `matrix_weights.rs` module and
`Config::MatrixWeightInfo`, independently of Attestation and hook weights.
Benchmarks exercise 128-node snapshots, maximum subnet metadata, pending-removal
sets, both hotkey paths, duplicate submissions and late reveal rejections. Each
dispatch reserves the componentwise maximum of its paths, not their sum.
Execution estimates retain a 20% margin over the largest measured timing sample;
generated proof estimates and database read/write charges are preserved.
Runtime integrity checks prevent increasing the benchmarked bounds silently.

The [calibration report](benchmark-results/matrix-submissions-2026-12-05/README.md)
contains raw results, exact regeneration commands, validation and updated capacity
projections. Matrix configuration calls retain their separate conservative
allowance; settlement reservations are unchanged by this submission calibration.

## Matrix ceiling of 128 (2026-12-05)

The default Matrix admission cap and runtime encoding/weight ceiling are now 128.
Governance may lower the admission cap but cannot raise it above 128. Attestation's
limits and the 64-node registration queue are independent. Matrix's separate slot
reservations already scale with its runtime ceiling; their provisional formulas
are unchanged. The [active/full-queue campaign](benchmark-results/matrix-active-queue-2026-12-05/README.md)
validated the 128-node paths, including a full queue, before adopting this ceiling.
The [128-node production validation](benchmark-results/matrix-cap-128-2026-12-05/README.md)
covers runtime bounds, signed calls, and compiled-Wasm submission weights.
Historical sections below retain the limits in force when those campaigns ran.

## Independent consensus slot reservations (2026-12-03)

Assigned subnet slots now dispatch to separate Attestation and Matrix handlers.
The Attestation reservation and settlement implementation live in
`consensus/attestation/slot.rs`; Matrix settlement and round-opening reservations
live in `consensus/matrix/slot.rs`. Matrix no longer borrows the Attestation
settlement/election envelope or pays its historical-submission selectors. Runtime
integrity checks validate each mechanism's complete mandatory path independently.

Matrix retains a conservative 450 ms execution allowance, split into 400 ms for
settlement and 50 ms for opening, with its own node-dependent database and proof
allowances. These reservations are provisional, not generated regression weights.
Direct Matrix opening reserves only opening. Shared physical cleanup, queue
admission and burn maintenance remain separately metered after mandatory work;
the dispatcher explicitly pays their lifecycle read.

Regression tests cover complete mandatory execution at the exact budget,
insufficient time/proof without partial settlement, independence from foreign
Attestation counters, and direct opening. Four extra benchmarks measure the real
Matrix `on_initialize` path with dense scores, close scores, failed credits and
reputation loss caps. The [validation report](benchmark-results/matrix-slot-separation-2026-12-03/README.md)
records the current 64-node hook charge and compiled-Wasm measurements. The Matrix
default and runtime ceiling remain 64.

## Matrix full-width score inputs (2026-12-03)

Matrix accepts the full u128 score range. The score layout and all scoring,
accuracy and reward-normalization formulas are unchanged; intermediate products
already use U256. Dense capacity fixtures now span the full u128 range. No extra
storage reads, writes, per-row normalization or production node-cap changes are
introduced. The arithmetic proof and boundary tests are documented in the Matrix
guide. Fixture checks do not recalibrate the provisional production reservations.

## Matrix performance threshold removal (2026-12-03)

Removing the configurable performance threshold shrinks each reputation policy
by 16 bytes. Existing zero-versus-positive performance checks retain their default
behavior. Scoring, normalization, accuracy, capacity fixtures and provisional
weight reservations are unchanged. Historical entries below describe earlier
configuration layouts.

## Matrix hybrid reputation (2026-12-01)

Active Matrix reputation uses a linear gain/loss rule around a hybrid raw-accuracy
threshold. The benchmark sorts at most 64 usable scorers once, then looks up each
median with that scorer excluded. A starting-reputation loss budget caps the final
result after service penalties. The configuration replaces one u128 tolerance and
two u32 exponents with two u128 values, growing each round snapshot by 8 bytes.
The reputation power/exponentiation helper is removed. The added
`capacity_matrix_reputation_cap` fixture exercises full-roster gains, both service
penalties, capped losses, reputation writes, credits, and the next round snapshot.
The capacity runner includes this case by default; the analyzer requires it and
includes its time and proof costs when determining the mandatory-slot bound.
Historical capacity timings predate this rule; fixture tests do not recalibrate
the provisional production reservations.

## Matrix quadratic scoring accuracy (2026-12-01)

Per-target accuracy now uses `max(0, 1 - (error / τ)²)` before averaging over
comparable assessments. The global `accuracy_error_threshold` defaults to Q18 0.5
and adds 16 bytes to `MatrixParameters` and each round snapshot. Settlement squares
τ once per calculation; each error below τ adds bounded U256 multiplication and
one division, while errors at or beyond τ contribute zero. There is no soft tail.
The 64-node bound and provisional weight reservations are unchanged. Historical
capacity timings predate this curve and do not calibrate its computation cost.

## Network-wide Matrix governance (2026-11-26)

Matrix policy is a single global storage value updated immediately through the
supermajority collective call `set_matrix_config`. Per-subnet configuration and
pending updates are removed. Snapshots grow by 64 bytes for configurable curve
exponents, commit percentage, performance threshold, promotion reputation, and
operational node limits. The quadratic case preserves exact arithmetic; other
positive u32 exponents use at most 32 binary-exponentiation iterations. Existing
capacity measurements predate this configuration change. The technical 64-node
bound and provisional weight reservations remain unchanged. New admission limits
can be lowered without invalidating existing admitted rosters.

## Matrix partial scoring (2026-11-26)

Matrix now accepts sorted subsets with absolute Q18 scores. Reveal stores the
submitted values without per-row normalization. Settlement accumulates a separate
weight denominator per target and uses mean absolute error only across overlapping
assessments for accuracy. Empty lists abstain; nonempty zero-only lists count as
assessments. Maximum encoded row length, result size, and the 64-node bound are
unchanged. Dense Matrix benchmark fixtures now use bounded absolute scores and
store the same values a reveal would store. Historical capacity timings predate
this algorithm and are not calibration for it. No production weights or node
limits were changed by this update.

## Matrix rewards for assessed workers (2026-11-26)

Reward normalization now includes all assessed Active targets, including nodes
that submit no scores or abstain. Each node result gains one byte for
`has_received_assessment`; the same flag governs received-performance reputation
checks. Matrix no longer applies the shared Attestation non-participation penalty.
The no-scores fixture expects unchanged reputation. Historical measurements and
provisional production weights are not recalibrated by this change.

## Matrix node-based participation (2026-11-26)

Matrix no longer uses a revealed-stake or validator-identity quorum. Any eligible
nonzero row is accepted, with zero stake retaining zero influence. Accuracy
references exclude the scorer's own row, replacing the per-validator aggregates
with subtraction from column totals. Reputation and Probation updates depend on
available evidence rather than identity turnout; `NoScores` retains allocation
and applies non-participation penalties. Matrix still requires three admitted nodes.

The obsolete reveal-quorum configuration field is removed from native and Solidity
calls and snapshots. Results report nonzero-row node counts. The old failed-quorum
capacity scenario is replaced with accepted sparse-stake and no-scores scenarios;
the capacity runner/analyzer now expect these scenarios. Historical raw results
and generated weights are unchanged. The historical campaigns below predate these
changes; fresh Wasm calibration is still required before increasing the 64-node cap.

## Matrix owner reputation policy (2026-12-01)

Matrix algorithm and reputation parameters now have separate types and authorities.
Owner updates and collective bound/configuration updates use the existing provisional
Matrix dispatch envelope. Opening a round reads one subnet schedule and global bounds;
its explicit database allowance grows by two reads. Splitting the snapshot fields
does not increase its encoded parameter bytes. Removing a subnet clears one additional
schedule key, included in cleanup write accounting. Runtime and capacity fixture tests
exercise these paths but do not recalibrate the provisional execution/proof weights.

## Matrix peer-relative reputation tolerance (2026-12-01)

Accuracy reputation now computes separate gain and loss cutoffs from the same
single peer sort. The new Q18 `reputation_accuracy_tolerance` adds 16 bytes to
`MatrixParameters`, each round snapshot, and the native configuration call/event.
The minimum accuracy and peer factor are explicitly named for gains. Cutoff
calculation adds bounded subtraction/max operations and one extra u128 per
in-memory threshold; storage writes and removal staging are unchanged. Existing
Matrix weights remain provisional. Capacity fixture tests validate execution and
configured envelopes, not a new timing/proof calibration of this policy.

## Matrix accuracy reputation (2026-11-26)

Matrix round parameters now include the Q18 disagreement tolerance and maximum
reputation decrease/increase. Settlement applies one bounded U256 quadratic per
Active node with an independent reference, reusing the existing reputation writes
and removal staging. The snapshot grows by 48 bytes and each result by one byte
per node to distinguish unavailable references from maximal disagreement.
Configuration and Solidity calls require the three new settings. Production
Matrix weights remain provisional; the capacity measurements below predate this
change and are not a recalibration of this implementation. Benchmark code and
generated weights are unchanged by this reputation update.

## Consensus mechanism dispatch guards (2026-11-25)

`propose_attestation` and `attest` require an existing Attestation subnet at the start of their
shared implementation helpers, before consensus writes or pending-node cleanup.
Their dispatch weights now add the existing bounded subnet-lifecycle read
allowance, covering one database read and the maximum subnet metadata proof.
Generated submission weights are retained; no new timing coefficients are claimed.
Matrix configuration, commit and reveal explicitly require Matrix.
New tests cover native calls and helpers, retained round evidence, quarantined
nodes, storage invariance on rejection, and successful Attestation calls.

## Required registration consensus choice (2026-11-25)

Registration now carries a required mechanism in its native and Solidity input.
The registration benchmark exercises Matrix's extra validation with maximum
metadata, bootnodes and initial-validator data. Twenty verified compiled-Wasm
samples peaked at 0.623058 ms, with 28 reads and 25 writes. Including production
RocksDB charges gives 3.823058 ms, below the existing 4.021741 ms allowance.
Estimated proof is 6,196 bytes versus the installed 10,292 bytes. Existing
registration weights are retained; no consensus execution weights change.

Validation passed: 1,296 pallet tests/benchmark fixtures (one existing ignored),
83 runtime tests, seven precompile tests and the optimized Wasm build. Existing
attestation assertions are unchanged; shared registration inputs explicitly
select Attestation. [Measurements and provenance](benchmark-results/registration-consensus-2026-11-25/)
record the exact runtime/source hashes, commands and raw results.

## Matrix capacity and block weight research (2026-11-25)

Compiled-Wasm probes cover 64, 128, 224, 256, 320, 352, 384, 448 and 512 nodes.
The combined dataset contains 1,700 timing samples and 170 storage measurements:
920 / 92 from the initial sweep and 780 / 78 from additional larger-state calls,
intermediate populations and a confirmation run at 512. Equivalent component
pairs avoid a global affine fit across quadratic work. The original runtime and
protocol source hashes were verified before reusing the optimized research Wasm.

512 is the largest tested population that fits a single subnet's mandatory work:
892.9 ms including RocksDB and selector allowance, and 6.69 MiB estimated proof.
That is 44.6% / 20.9% of the full 2,000 ms / 32 MiB block, or 89.3% / 41.8% of
the 1,000 ms / 16 MiB Network hook allowance. Its projected Matrix-only peak,
including scheduled commits and block base, is 1,002.7 ms / 8.92 MiB. 448 nodes
use 640.0 ms for mandatory work and leave more hook execution headroom.

With all 16 subnets submitting complete matrices, 352 is the largest tested
population fitting the Matrix-only block and normal-transaction budgets, but
uses about 99% of the normal proof allowance. Reserving the entire Network hook
allowance every block reduces the largest tested passing population to 256.
224 retains at least 20% of the remaining submission allowance. These are
projections from measured per-call profiles, with explicit traffic assumptions;
they are not end-to-end full-network block-import measurements.

The current 64-node runtime still charges provisional fixed weights. Its tested
hook reservation is 572.218 ms / 4.44 MiB, and each signed Matrix submission
books 29.745787 ms. New signed Executive checks admit 33 commits or 33 reveals
after reserving the full Network hook allowance, then reject the next call for
weight exhaustion. Both runtime Matrix capacity tests pass, including nonce and
storage checks, rejection rollback, settlement and the next snapshot. The initial
36 Matrix tests/benchmark fixtures remain unchanged. All timed Wasm scenarios
ran with verification, separately from compilation and native tests.

The [Matrix guide](src/consensus/matrix/README.md#capacity-measurements--2026-11-25)
contains per-size block percentages, submission costs, assumptions and reproduction
commands. [Original data](benchmark-results/matrix-2026-11-25/) and
[follow-up data](benchmark-results/matrix-block-weight-2026-11-25/) retain raw
samples, CSV/JSON analysis, runtime/source hashes, commands and validation logs.
Production consensus code, generated weights and the Matrix bound of 64 are
unchanged by this research. The ordinary runtime artifact hash is unchanged.

## Deferred subnet configuration and node cleanup (2026-11-26)

`do_remove_subnet` now has one fixed reservation. It takes `SubnetsData`, clears reusable
name/repository/friendly-ID and slot mappings plus authority/registration records, subtracts scalar
membership totals once, and enqueues a compact `RemovedSubnetCleanupQueue` job. Repeated removal
cannot reset cleanup progress or subtract counters again. No node count, initial-validator map,
node metadata, pending-removal set, or global cleanup queue is decoded to select removal weight.

The merged worker has 64 stages covering 40 singleton deletions, 13 node/index prefixes and
11 consensus-history prefixes. Matrix adds four configuration keys plus commitments, rows,
results and rounds. The eight Matrix stages use the largest existing key-only cleanup reservation
until measured separately. The historical measurements below predate these additions. A step removes one key or probes one empty prefix. Values are never
decoded. Selection rotates individual jobs in storage-key order, with at most 256 steps per pass.
Every step reserves execution time, proof size, and progress persistence before touching storage.
A local raw-key cursor advances within a pass; persisted stage plus remaining keys resume later.
Financial retries and individual-node metadata jobs run first; live-history pruning and whole-subnet
cleanup alternate priority. Existing metadata jobs safely overlap whole-subnet cleanup.

Ownership and all financial state stay out of garbage collection, including zero-balance node
ownership, pool generations, unbondings, queued payments, and slash reservations. Withdrawals use
the current validator coldkey. Only a live subnet can impose a node minimum or intercept a call
for quarantine cleanup. Election, queue maintenance, settlement, node mutation, and live node RPCs
check the parent subnet; existing helper costs compose the measured liveness read. The contract
node read envelope includes its additional parent read. Raw admission/removal/promotion helpers
are internal and require the enclosing live-subnet check, keeping it outside per-node loops.

Measurements use pinned CLI 60.0.0, compiled Wasm, 20 repeats, proof recording, and verification.
Fixed removal fixtures fill the 512 admitted / 64 queued node ceilings, maximum subnet metadata,
and all physical slots. Activation separately measures successful activation and removal; its
weight uses their componentwise maximum. Epoch preliminaries sample every production subnet count
from zero to 16. Each of the 63 stages has populated and empty measurements (20 execution samples
and one storage sample per case). Heterogeneous stages are never fitted to an affine `s` model:
the merger installs their individual maxima with 10% plus 1 microsecond execution margin, a
4 KiB trie allowance, and at least two reads plus one write. Progress persistence has its own
measured weight and an additional trie/dispatch allowance. Incomplete stage data is rejected.

```bash
bash .maintain/benchmark-subnet-cleanup.sh /tmp/network-subnet-cleanup-benchmarks
python3 .maintain/merge-subnet-cleanup-weights.py /tmp/network-subnet-cleanup-benchmarks
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s .maintain/tests \
  -p 'test_subnet_cleanup_weights.py'
```

The verified benchmark runtime SHA-256 is
`2e7266421604a4f5a36c0808237d35b8ece4628e5a46095ce3a851cd5f61bf85`.
Immediate removal performs **16 reads and 22 writes**, independent of node population and cleanup
backlog. Its production RocksDB reservation is **3.013019 ms and 346,868 proof bytes**. Owner and
collective removal reserve 3.094372 ms / 347,035 bytes and 3.137585 ms / 346,831 bytes respectively.
The largest individual cleanup-stage reservation is 0.3296323 ms / 5,317 bytes, before the separate
selector/progress costs. These are charged weights from the measured models, not end-to-end block
timings. All 3,171 recorded timing/storage samples fit their installed time and proof envelopes.

The benchmark-enabled pallet suite passed 1,272 tests (one existing ignored test). After installing
the final measurements, all 15 focused cleanup/benchmark checks passed. Four merger tests verify
per-stage coverage, rejection of missing samples, preservation of unrelated models, and enum order.
The final runtime checks passed: 17 production tests, 24 Revive contract tests (including first-call
withdrawal before/after cleanup and precompile benchmark fixtures), the runtime integrity check,
and six precompile ABI/coverage tests. The broader Python tooling suite still has an existing
`test_node_metadata_weights` assertion expecting four manual allowances; the unchanged baseline
already contains eight. The focused cleanup merger suite passes independently.

The runner records the source archive/diff, runtime hash, raw samples, and generated fixed models.
The per-stage table and both fixed-model implementations are installed together. Idle storage
reclamation remains best effort; a busy chain can retain residual records indefinitely without
blocking exits or allowing removed subnets to resume consensus.

## Batched consensus failures and hook refunds (2026-11-24)

Reward settlement collects failed operations in memory, then appends the original individual
FIFO records in one batch. The queue cursor and `ConsensusOperationsQueued` event are
written once per nonempty batch. The event carries the subnet, first wrapping operation ID,
record count, and shared expiry. Idle retry, expiry, frozen recipients/generations, payout
amounts, and slash reservations retain their behavior. Early settlement returns still flush
the batch. Failed slashes retain their separate atomic reservation and single append.

Persistence was subsequently made infallible at the application level: reward appends no
longer open a transaction or return an error, and single-slash appends perform all reservation
validation before the first write. There is no fallible step between the reservation and FIFO
writes. Reward allocation reporting is checked before crediting instead of asserting after it,
and missing-proposer event capacity cannot panic the slot. The measured weights below are
retained conservatively; removing the enqueue transaction does not claim new lower coefficients.
Benchmark fixtures now exercise the infallible reward appender.

Slot admission reserves the measured maximum batch (`historical_items + 3`), then the hook
returns unused enqueue weight to the block in both dimensions. The refund cannot reduce the
rejected/cancelled settlement envelope or any non-enqueue work. The internal meter keeps the
full reservation through optional work; the refund itself does not change that admission.

Measurements used the pinned-SDK node CLI 60.0.0, compiled Wasm, proof recording and
verification, 50 steps, 20 repeats, and maximum time/PoV analysis. Empty and nonempty queues
each have 1,000 timing samples and 50 storage samples over 1–515 records; the single append
has 20 timing samples and one storage sample. Every recorded sample fits its charged time
and proof model. Both weight implementations take the componentwise maximum of the two batch
models, and the independent single-append method retains its previous floor.

```bash
SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 SKIP_PALLET_REVIVE_FIXTURES=1 \
  cargo build --release --locked --offline -p hypertensor-runtime --features runtime-benchmarks
CONSENSUS_ENQUEUE_SKIP_BUILD=1 \
  bash .maintain/benchmark-consensus-enqueue.sh /tmp/network-consensus-enqueue-benchmarks
python3 .maintain/merge-consensus-enqueue-weights.py \
  /tmp/network-consensus-enqueue-benchmarks/weights.rs
```

The runner records the commit, source diff, runtime hash, raw measurements, CLI output, and
partial generated weights. The benchmark runtime SHA-256 was
`17a552a1a81deec7653ed8f39536dd38b845f2eefd0b495a9d4cac5ca5c1a5f8`.

With production RocksDB costs, the 515-record batch reserves 53.046412128 ms and 1,837 proof
bytes, versus the former repeated single-append reservation of 288.292880 ms and 994,465 bytes.
For the same healthy 512-node slot with the minimum queue component, mandatory-plus-optional
hook accounting falls from 859.744928280 ms to 571.452048280 ms after refund (42.99% to 28.57%
of a 2,000 ms block). Proof accounting falls from 14,771,930 to 13,777,465 bytes (44.02% to
41.06% of 32 MiB). These are charged-weight calculations using measured component models,
not new end-to-end execution timings or an increase to the supported 512-node limit.

Validation passed: 1,257 pallet tests and benchmark fixture checks (one existing ignored test),
17 production-runtime tests, and the runtime integrity test. The expanded failure suite also
passes at 512 nodes: a healthy round refunds the entire batch allowance in both dimensions,
while failures at every destination persist all 515 operations without an enqueue refund.
Coverage includes partial failures, zero-score early returns, FIFO wraparound, atomic slash
reservations, unchanged idle retries, and exact/insufficient mandatory-slot budgets.
Transaction-limit fault injection covers accepted rounds at both 4 and 512 nodes, rejected
rounds, and missing proposals. Every round completes and elects again; failed rewards and
reserved slashes survive for exactly-once idle payment after the injected failures are repaired.
An invalid slash reservation still leaves both the queue and existing reservations unchanged.

## Single-call Overwatch submissions (2026-11-22)

Commit and reveal now accept one successful complete batch per node and epoch.
Invalid batches, duplicate subnet IDs, and repeat submissions fail without writes;
only successful native calls return `Pays::No`. Reveal completeness uses stored
commitments and the hard subnet bound, including after subnet removal or a decrease
of the mutable admission limit.

The successful commit fixture starts with no commitment row, and the successful
reveal fixture starts with no reveal row for its caller. Other nodes populate the
maximum aggregate state. Five extra benchmarks cover a late invalid commit, a
repeat commit, an incomplete reveal against a maximum commitment row, a late hash
mismatch with maximum-length salts, and a repeat reveal. Fixed rejection envelopes
apply at every submitted length, so small rejected calls cannot undercharge reads
of maximum-sized rows. The existing bounds remain part of the componentwise maximum.
Only `commit_overwatch_subnet_weights` and `reveal_overwatch_subnet_weights` changed
in the two weight implementations; the `WeightInfo` interface is unchanged.

Measurements used the pinned-SDK node CLI 60.0.0 and a rebuilt benchmark runtime,
compiled Wasm, proof recording and verification, 50 steps, 20 repeats, and maximum
time/PoV analysis. Both successful benchmarks sampled every batch size from 1 to
16 (1,000 timing samples each); each fixed rejection case has 20 timing samples.
The runtime Wasm SHA-256 was
`70116f95e5ebdb87e968672ed2f9f48c412e7e2203107b6c4ace85bc15223672`.
The generated artifact's UTC date is 2026-11-23; the local run date above is
America/New_York.

```bash
SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 SKIP_PALLET_REVIVE_FIXTURES=1 \
  cargo build --release --locked -p hypertensor-runtime --features runtime-benchmarks
OVERWATCH_SUBMISSIONS_SKIP_BUILD=1 \
  .maintain/benchmark-overwatch-submissions.sh /tmp/overwatch-submission-benchmarks
python3 .maintain/merge-overwatch-submission-weights.py \
  /tmp/overwatch-submission-benchmarks/weights.rs
```

The runner records the source diff, source commit, Wasm hash, raw measurements,
CLI output, and partial generated weights. Use a node built against the pinned SDK;
the standalone bencher described below has an incompatible host interface.

Validation passed: 963 network tests (one existing ignored test), 164 Overwatch
tests and benchmark fixture checks with `runtime-benchmarks`, and four targeted
runtime tests against the merged weights. The signed capacity test uses 16 entries,
64-byte reveal salts, the full opening snapshot, and the network's maximum hook
reservation. Native encoded commits/reveals are 686/1,486 bytes; successful calls
pay zero inclusion fees with zero tips, while rejected calls pay fees. The precompile
test also verifies batch rejection and preserves contract gas charging. Formatting
checks still report pre-existing differences outside the changed code.


## Fixed subnet delegation minimum (2026-11-08)

Activation, periodic survival checks, and RPC reporting now read the configured base balance
directly. The factor setter and formula helper benchmarks and weight methods were removed.
There are 239 surviving `WeightInfo` methods in the trait and in each implementation. The
activation fixture no longer seeds other subnets solely to measure a delegation scan; epoch
preliminaries still exercise the bounded subnet scan, health checks, and capacity recheck.

The two affected weights, `activate_subnet` and `do_epoch_preliminaries`, were regenerated from
the release benchmark runtime using the matching node CLI, compiled Wasm, 50 steps, 20 repeats,
maximum timing/PoV analysis, proof recording, and verification. The current production runtime
caps physical subnets at 16, so the explicit range is 0–16; the recorded samples include every
integer in that range, including the empty network and maximum capacity. Both implementations
retain their existing capacitor-removal and pending-liability safety allowances. All other
surviving weight method bodies are unchanged.

```bash
SKIP_FRAME_STORAGE_ACCESS_TEST_RUNTIME_WASM_BUILD=1 SKIP_PALLET_REVIVE_FIXTURES=1 \
  cargo build --release --locked -p hypertensor-node --features runtime-benchmarks
target/release/hypertensor-node benchmark pallet \
  --runtime target/release/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm \
  --genesis-builder runtime --pallets pallet_network \
  --extrinsic activate_subnet,do_epoch_preliminaries \
  --low 0 --high 16 --steps 50 --repeat 20 --min-duration 0 \
  --wasm-execution compiled --output-analysis max --output-pov-analysis max \
  --output /tmp/subnet-minimum-weights.rs \
  --json-file /tmp/subnet-minimum-measurements.json \
  --template .maintain/frame-weight-template.hbs
```

The skip flags bypass unrelated SDK test-runtime and Revive fixture builds; they do not skip
the Hypertensor benchmark Wasm. The installed standalone bencher 0.11.0 uses an incompatible
storage-key host interface, so this regeneration uses the node built against the pinned SDK.
Validation passed: 877 network tests (one existing ignored test), 36 collective tests,
258 benchmark/capacity tests, eight runtime tokenomics tests, and the precompile call-manifest
test. The manifest now contains 156 calls with all surviving indices unchanged.

## Node classification follow-up (2026-10-17)

The runtime now uses Queued, Probation, and Active. In the historical measurements below,
"active nodes" meant the admitted population, now represented by `TotalAdmittedSubnetNodes`;
"registered nodes" meant Queued nodes. Pending-removal storage and removal weight methods now
use admitted/queued terminology. The earlier measurements and conclusions below predate this
change. Test and benchmark fixtures now use the three-state schema, with dedicated lifecycle,
RPC, and contract-code coverage. Surviving weight coefficients have been retained. Fixture tests
do not regenerate measured weights: mixed Probation/Active settlement, mass promotion, and removal
branches still need benchmarking before claiming lower block weight or renewed weight coverage.

Symbol references and example commands below use current admitted/queued names; archived measurements
retain their original source. The metadata weight-generation list now contains 57 surviving methods.
Its merge helper preserves both pending-removal scan allowances under their current names, with a
regression check against both weight implementations. These tooling corrections do not change any
weight coefficient or establish new benchmark coverage.

## Automated Overwatch eligibility-removal addendum (2026-08-31)

Validator reputation and the automated Overwatch qualification policy were deleted directly. The
benchmark and weight interfaces consequently removed the five reputation-factor and qualification
setters while preserving every surviving dispatch index. The remaining schema has 220 ordinary
benchmarks, 220 `WeightInfo` methods, and 220 methods in each generated implementation. Two
`#[benchmark(extra)]` cases measure sole-pending-participant owner and collective removal without
adding public weight methods.

Thirty-seven affected public weights were regenerated from the release runtime with compiled Wasm,
50 steps, 20 repeats, proof recording enabled, and verification enabled. These runs used the
bencher's default min-squares timing analysis and median-slopes measured-PoV analysis. Fixtures,
not statistical extrapolation, establish the protocol maxima: 64 Overwatch nodes, 17 subnets, a
1,088-record reveal cohort, maximum prior latest-effective inputs/cache, and maximum current plus
pending removal state.

The lifecycle fixtures now enforce the following reachable states:

- commit grows a cumulative 16-entry row to its 17-entry bound;
- reveal starts from the maximum reachable 64-node by 17-subnet cohort while leaving the measured
  entries absent;
- rollover snapshots 64 canonical active owners and exact close-time stakes;
- all four settlement regions replace maximum prior retained inputs and effective cache state;
- allocation reads a valid 17-key latest-effective cache rather than finalized history;
- normal removal purges maximum current, pending, peer-index, and latest-effective state; and
- the two extra cases remove the sole pending participant and finalize an explicit empty epoch.

The public removal weights are component-wise envelopes of the normal and sole-pending cases. The
owner envelope is `(2_789_295_000 ref-time, 38_357 proof bytes, 22 reads, 35 writes)`; the collective
envelope is `(2_935_629_000 ref-time, 37_726 proof bytes, 20 reads, 35 writes)`. The same values and
storage annotations are present in the generic and RocksDB implementations.

Final validation after the guarded 37-method, two-implementation splice was:

- ordinary pallet regression tests: 785 passed, 0 failed;
- generated benchmark harness: 222 passed, 0 failed (220 public plus two extras);
- RPC wire-shape tests: 6 passed, 0 failed; custom RPC tests: 3 passed, 0 failed;
- pallet, runtime-benchmark runtime, and runtime API checks passed;
- structural parity and component-wise removal-envelope assertions passed;
- `cargo fmt --all -- --check` and `git diff --check` passed; and
- the repository-wide search found no deleted eligibility/reputation symbol.

## Reward-first pending-removal addendum

Reward settlement no longer performs physical node removal. It writes at most one bounded admitted-node
set and one bounded queued-node set per subnet settlement, emits one bounded event, and leaves
physical cleanup to independently admitted post-election work or authenticated node calls. The
old four-removals-per-settlement model and `MaxConsensusNodeRemovalsPerSettlement` selector have
therefore been retired.

The benchmark fixtures now assert logical quarantine rather than inline deletion:

- rejected settlements stop after marker persistence and retain all physical nodes;
- accepted queue removal retains the queued record, removes it from `SubnetNodeQueue`, and
  writes `PendingQueuedNodeRemovals`;
- regular election uses the physical candidate count for selection while persisted eligibility is
  filtered through one pending-set snapshot;
- proposal fixtures exercise the frozen elected-round source and the two pending-set reads.

The focused compiled-Wasm regeneration was run at 50 steps and 20 repeats. The two pending-set scan
selectors, election, proposal, and every affected
node-addressed dispatch now use measured storage metadata and timing constants. Election and
proposal still compose the scan selectors at their reachable maximums because their normal
fixtures cannot simultaneously maximize pending-set decoding and successful output persistence.

Settlement keeps one small conservative marker envelope in addition to its generated branch. This
represents the independent maximum admitted-node marker insertion case, which is mutually exclusive with
paying every healthy node in the accepted fixture. Per-node physical cleanup reserves the complete
generated admitted/queued removal branch plus marker clearing before mutation; dispatch cleanup
uses the dynamic maximum branch surcharge. These deliberate compositions favor a simple auditable
upper bound without coupling reward completion to cleanup capacity.

## Outcome

The requested benchmark paths were compared with their runtime implementations, hook-side
weight selection, storage access patterns, and all protocol paths that can grow the measured
collections. The previous models were not uniformly safe: several `Linear` components described
the wrong cardinality, some unbounded encoded values had no enforced runtime ceiling, correlated
dimensions were sampled as if they were independent, and several hook branches were not composed.

Those gaps are now corrected. Every variable collection used by the requested paths is either:

- bounded by a compile-time protocol limit that matches the benchmark domain;
- selected through a compact scalar maintained with the collection; or
- covered by a fixed maximum-value benchmark when its cost does not vary independently.

No known undercharged branch remains in the fourteen requested areas. Some hook reservations are
intentionally conservative; those cases are listed below.

## Enforced benchmark domains and selectors

The following limits are now protocol invariants rather than assumptions made only by fixtures:

| Domain | Bound | Weight-selection storage |
|---|---:|---|
| Physical subnet records, including the rotation subnet | 17 | `TotalSubnets` |
| Admitted/electable nodes per subnet | 512 | `TotalAdmittedSubnetNodes`, `TotalSubnetElectableNodes` |
| Nodes owned by one validator | 512 | `TotalValidatorNodes` |
| Queued entries and initial-validator identities | 64 | `TotalSubnetNodes - TotalAdmittedSubnetNodes`; bounded registration inputs |
| Overwatch nodes | 64 | `TotalOverwatchNodes` |
| Overwatch reveal subnets | 17 | `ActiveOverwatchRevealStats` |
| Overwatch reveal records | 1,088 (`64 * 17`) | `PendingOverwatchSettlement.reveal_records` |
| Ready-swap queue | 1,000 | `SwapQueueCount` |
| Pending admitted removals per subnet | 512 | `PendingAdmittedNodeRemovals` bounded set |
| Pending queued removals per subnet | 64 | `PendingQueuedNodeRemovals` bounded set |
| Overwatch reveal salt | 64 bytes | `BoundedVec` in `OverwatchReveal` |
| Validator-owned nodes repaired lazily after subnet removal | 512 | `TotalValidatorNodes`; owner-local dispatches reserve the maximum cleaner weight |

Integrity checks reject incompatible runtime configurations. Registration and owner updates also
check caller-controlled map/set cardinality before iteration. The union of the stored initial
whitelist and historical `InitialValidatorData` keys cannot exceed 64, preventing repeated
whitelist rotation from growing a removal proof outside the generated domain.

## Function-by-function review

| Requested function | Model now used | Storage/proof state represented | Result |
|---|---|---|---|
| `commit_overwatch_subnet_weights` | `x = 1..17` distinct live subnets | `SubnetsData` is max-filled for each per-item existence read. The node's bounded commit row starts with `17 - x` disjoint entries, so every sample decodes and rewrites a cumulatively full 17-entry row. Duplicate/invalid subnet filtering cannot increase work beyond `x`. | Correct after update. Repeated-call subnet churn cannot exceed the row bound, and validation completes before the single row write. |
| `reveal_overwatch_subnet_weights` | `x = 1..17` new reveal records | Reads `x` maximum-length committed hashes/salts and rewrites one bounded reveal row. `ActiveOverwatchRevealStats` and all other reveal rows start at the largest reachable subnet/record pre-state while leaving exactly the measured entries absent. | Correct after update. The salt, row, and aggregate proof sizes are bounded and maximized, and validation completes before either aggregate or row storage is written. |
| `set_validator_node_delegate_stake_weights` | `x = 1..512` submitted entries plus the fixed maximum cleanup weight | The live fixture spreads ownership across subnets with maximum metadata. The extra `set_validator_node_delegate_stake_weights_stale` fixture starts with 512 nodes and replaces allocations for 511 survivors. | The setter checks each owned subnet once. A valid update overwrites the weights once and repairs ownership and the counter only when a subnet has disappeared. |
| `elect_validator` | `x = 3..512` physical candidates | Max-fills the physical election-slot vector. Both bounded pending sets are loaded once; candidate filtering and the circular successor scan are then in memory. | Hook admission reserves the election model with the maximum pending-set scans. |
| `do_remove_subnet` | Fixed immediate removal | Takes the maximum-size subnet record, frees reusable mappings and the bounded physical-slot set, removes authority/registration records, subtracts scalar membership counts, and enqueues a compact cleanup job. No node/metadata prefixes or initial-validator maps are read or deleted. | Replaced by the November deferred-cleanup measurements above. Validator-wide indexes retain their separately benchmarked owner-local repair. |
| `remove_admitted_subnet_node` | `n = 1..512` total nodes owned by the validator; small and large `e` election-state regions plus dispatch wrappers | Max-fills `ValidatorSubnetNodes`, `ValidatorNodeDelegateStakeWeights`, node/index records, and election slots. A separate `SubnetNodeValidatorId` selector is charged before the branch model. | Correct after update. Models no longer use outer-subnet count and same-subnet count as incomplete proxies for total encoded ownership. |
| `remove_queued_subnet_node` | `n = 1..512` total validator ownership and `r = 1..64` queued entries; dispatch wrapper included | Covers queue decode/rewrite, queued node value, ownership and allocation maps, scalar counters, and indexes. | Correct after update. Runtime selector values are maintained on registration and all removal paths. |
| `handle_subnet_emission_weights` | `x = 1..17` eligible subnet rounds plus an empty branch | Iterates subnet keys, reads every elected round, and uses maximum 512-entry eligible node/identity collections so `contains_key` proofs are measured at the reachable encoded maximum. Both branches independently seed a valid 17-key effective Overwatch cache, including raw keys for subnets no longer live. | Correct after update. Empty live state has its own fixed benchmark without assuming an empty latest-only cache. |
| `execute_ready_swap_calls` | Queue `q = 1..1000`; homogeneous ready prefixes `x = 1..1000`; three mixed vertices `x = 3..1000` | Separates `SwapQueueOrder` decode/rewrite from per-call work. Validator and subnet destinations use max-filled metadata; refunds use maximum unbonding ledgers. Mixed validator-, subnet-, and refund-dominant fixtures include the union of all branch proofs. Public swap benchmarks enqueue into a queue at `MaxSwapQueueLength - 1`. | Correct after update. Hook binary search and final consumption use the same homogeneous/mixed envelope, including the 1,000-call boundary. Existing-destination credit rejection followed by an exact refund is covered by adding one complete refund model per admitted call. |
| `do_epoch_preliminaries` | `x = 0..16` production physical subnet records | Uses maximum `SubnetsData` values and the shared funding threshold. Actual removal is admitted separately through the fixed `try_do_remove_subnet` reservation. | Regenerated without the former node-count removal selectors. No removal read occurs before its complete fixed reservation fits. |
| `advance_overwatch_epoch` | Fixed maximum close with 64 revealing nodes; separate no-op branch | The close fixture seeds 64 canonical validator-to-Overwatch-node relationships with unequal 18-decimal stakes, then verifies the complete bounded settlement snapshot. | Correct after snapshot update. The fixed weight covers every membership and stake read needed to build the close-time snapshot; later node removal may purge an entry before settlement. |
| `calculate_overwatch_rewards` | Empty; `r = 1..17`; `r = 17..64`; `r = 64..1088` | The three regions reflect the correlation between at most 64 revealing nodes and 17 revealed subnets. Fixtures seed an exact reveal matrix, compact pending header, matching close-time stakes with exponent `0.9`, and the maximum prior 64-node by 17-subnet latest-only input/cache that finalization replaces. | Correct after snapshot update. Boundary values use the component-wise maximum of adjacent regressions, and even an empty new epoch measures replacement of maximum prior latest-only state. |
| `emission_step` | Accepted/rejected `h = 3..512`; accepted queue `q = 1..64`; below-min reputation `h = 3..512`; non-attestors `a = 1..509`; missing and selector branches | Settlement fixtures include bounded marker writes and no physical deletion. Election, cleanup, queue admission, and burn maintenance are independently admitted after the complete settlement envelope. | Regenerated. The accepted path composes both reputation loops and the settlement-only marker reserve; physical-removal weights are consumed only by deferred cleanup. |
| `propose_attestation` | 512-node frozen rounds | Loads both pending sets once, filters scores before canonical duplicate/overflow handling, and filters reward/quorum/attestor snapshots from the frozen elected round. | Regenerated. The generated proposal weight retains measured maximum pending-set scan compositions. |
| pending cleanup and node calls | Admitted scan `a = 1..512`; queued scan `r = 1..64`; physical admitted `n,e`; physical queued `n,r`; normal and pending dispatch branches | `pending_admitted_removal_scan(a)` and `pending_queued_removal_scan(r)` cover bounded-set decode/materialization plus a full deterministic membership scan. Slot cleanup then uses the existing complete generated physical removal branch per admitted ID. Node-addressed dispatches select the pending branch dynamically after authentication and reserve maximum admitted/queued cleanup plus marker proof. | Correct after focused regeneration and conservative maximum-branch composition. |
| `precheck_subnet_consensus_submission` | `x = 3..512` snapshot entries plus a missing branch | Uses the elected round and consensus snapshot at `x`, with proposal args and attestation payloads stored separately from the compact main submission. `SubnetConsensusSubmissionMaxItems` lets the hook reserve `x` without decoding the large value first. | Correct after update. All caller-controlled consensus vectors are capped at 512 before iteration. |
| `calculate_subnet_weights` | `x = 0..17` eligible subnets | Uses maximum-size elected rounds for each historical subnet-election membership check and exact latest-effective Overwatch/default inputs. | Correct after update. Zero-subnet state remains explicitly sampled, and historical Overwatch outputs are not an allocation fallback. |

## Storage correctness notes

The selectors used by hook-side weight admission are deliberately scalar storage values. Reading a
large `Vec` or `BTreeMap` to learn its length before reserving its weight would itself be
undercharged. The runtime therefore maintains `TotalValidatorNodes`, `TotalSubnetElectableNodes`,
`SwapQueueCount`, `SubnetConsensusSubmissionMaxItems`, and compact Overwatch settlement/reveal
statistics on every mutation path. Tests cover their registration, activation, removal, settlement,
and queue-consumption updates.

Some storage values remain encoded as ordinary `Vec`/`BTreeMap` types, but their growth paths now
enforce the same compile-time limits used by their benchmark. This applies in particular to the
initial-validator whitelist/history, validator ownership/allocation maps, and
consensus submissions. Maximum-value fixtures are used where a value contributes proof size but
does not provide an independent runtime selector.

Subnet removal immediately detaches lifecycle state and membership totals. Configuration, node
records/indexes, and subnet-local consensus history are deleted incrementally by `on_idle`. The
worker never scans a global backlog or changes counters or balances. Owner-wide validator
ownership/allocation entries and Overwatch forward peer entries retain bounded owner-local repair.
Validator node registration, self-removal and explicit allocation updates reserve the fixed
maximum `clean_validator_subnet_nodes()` weight. Even a short or rejected allocation update can
require checking a full ownership map. Registration combines pruning and insertion in one
allocation write. Node removal deletes just the affected entry and leaves all other percentages
unchanged. Overwatch peer updates scan only that node's bounded 17-subnet map. RPC output filters
stale Overwatch forward entries until the owner next updates.

On 2026-12-12, compiled Wasm checks with CLI 60.0.0, 50 steps and 20 repeats measured
18 reads and 3 writes for cleanup of one deleted subnet at 512 nodes. Allocation replacement
at 512 nodes measured 27 reads and 4 writes. Replacement with one deleted subnet measured
27 reads and 6 writes, including the ownership and count repairs. All timing samples with
RocksDB charges and recorded proofs fit the composed reservations. The existing generated
weights remain conservative. The update call adds the cleanup reservation to its existing
per-entry model.

Two surviving generated helper methods (`insert_node_into_election_slot`
and the informational `calculate_subnet_weights`) have no
direct `WeightInfo` call site; they execute inside outer benchmarked paths. The former graduation
weight method has been removed. `promote_probation_node_to_active` is now an extra benchmark, not
a standalone `WeightInfo` method; its settlement coverage still requires measured regeneration.

`SubnetNodeValidatorId` is retained as exit-state after a node leaves so staking/unbonding claims
can still resolve ownership. Removal benchmarks and cleanup assertions intentionally account for
that retained state rather than assuming the mapping is deleted with live node data.

## Intentional conservative reservations

- Immediate subnet removal uses a fixed benchmark. Idle stages use per-stage maxima of their
  populated and empty cases, with execution and trie allowances; each step reserves progress
  persistence before deleting anything.
- Emission admission takes the maximum complete accepted, rejected, and missing branch
  envelopes when compact state cannot identify the branch
  cheaply. Independent pending-set or marker envelopes remain composed where maxima are mutually
  exclusive in a single benchmark fixture.
- Ready-swap admission uses the maximum homogeneous/mixed affine vertex, adds the one-item
  boundary reserve at a 1,000-call mixed prefix, and composes one complete refund allowance per
  call so failed destination credit plus refund is covered.
- Lifecycle guards compose the measured `subnet_existence_check` cost into election, settlement,
  queue maintenance, and node-addressed dispatch budgets. The dispatch surcharge reserves six
  checks to cover selection, authentication, and nested helpers conservatively.
- Empty historical queues are occasionally charged at the one-item queue boundary. This is an
  overcharge only; no variable collection is read without a prior reservation.

These choices trade some block capacity for a simple, auditable upper bound. None is an
undercharge.

## Validation and weight generation

Validation was repeated after the affected generated weights were merged into the complete weight
file:

- `cargo check -p pallet-network --features runtime-benchmarks`
- `cargo check -p hypertensor-runtime --features runtime-benchmarks`
- all generated pallet benchmark tests: 223 passed, 0 failed
- ordinary pallet unit/regression tests: 765 passed, 0 failed
- `cargo fmt --all -- --check`
- `git diff --check`
- release runtime rebuilt with `runtime-benchmarks`; its benchmark list contains all 223 methods

For the 2026-08-30 pending-removal addendum, final validation is:

- `cargo check -p pallet-network --lib`
- `cargo check -p pallet-network --features runtime-benchmarks`
- `cargo check -p hypertensor-runtime --features runtime-benchmarks`
- `cargo build --release -p hypertensor-node --features runtime-benchmarks`
- all generated pallet benchmark tests: 225 passed, 0 failed
- ordinary pallet unit/regression tests: 787 passed, 0 failed, including all 18 focused
  pending-removal regressions
- focused compiled-Wasm regeneration: 2 pending scans, 3 election branches, 2 proposal
  branches, 10 node-addressed dispatches, and 8 settlement branches at 50 steps and 20 repeats
- structural parity: 225 active benchmarks and 225 methods in the trait and each `WeightInfo`
  implementation
- `cargo fmt --all -- --check`
- `git diff --check`

The focused pending-removal regeneration rebuilt the benchmark runtime and used the same settings
as the existing generated file. The equivalent command shape with current benchmark names is:

```bash
cargo build --release -p hypertensor-node --features runtime-benchmarks
/home/bob/.cargo/bin/frame-omni-bencher v1 benchmark pallet \
  --runtime target/release/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm \
  --pallet pallet_network \
  --extrinsic elect_validator,pending_admitted_removal_scan,pending_queued_removal_scan,propose_attestation,attest,remove_subnet_node,update_node_hotkey,add_node_stake,remove_node_stake,update_node_unique,update_node_non_unique,update_node_peer_info,update_node_bootnode_peer_info,update_node_client_peer_info,emission_step,emission_step_accepted_queue_mutations,emission_step_accepted_queue_mutations_front,emission_step_accepted_below_min_weight_reputation,emission_step_accepted_non_attestor_reputation,emission_step_missing,emission_step_rejected \
  --steps 50 \
  --repeat 20 \
  --wasm-execution compiled \
  --output-analysis max \
  --output-pov-analysis max \
  --output /tmp/pallet_network_pending_weights.rs \
  --template ./.maintain/frame-weight-template.hbs
```

Only the selected generated regions were merged. The pending-set scan selectors remain composed
into election/proposal and cleanup because maximum pending-set decoding and maximum successful
output persistence cannot be reached in one fixture. Settlement retains its explicit marker reserve because its
maximum healthy payout fixture and maximum threshold-crossing marker writes are mutually exclusive.

A post-generation structural audit also confirmed that all 225 active `#[benchmark]` functions
match the 225 `WeightInfo` methods and both generated implementations. Every one of the 47 `u32`
components has a positive measured reference-time slope, every component argument is consumed,
and no placeholder, alias, zero-weight, or retired method remains. All runtime `WeightInfo` call
sites resolve.

The fourteen weights affected by queued-swap principal safety were regenerated individually from
the rebuilt compact WASM with proof recording and verification enabled: the four public swap calls,
the two wallet-funded add calls, the two destination-credit helpers, and the six homogeneous/mixed
execution branches. Unaffected methods retain their previously generated values. Each affected
benchmark used:

```bash
/home/bob/.cargo/bin/frame-omni-bencher v1 benchmark pallet \
  --runtime target/release/wbuild/hypertensor-runtime/hypertensor_runtime.compact.compressed.wasm \
  --pallet pallet_network \
  --extrinsic <affected-benchmark> \
  --steps 50 \
  --repeat 20 \
  --wasm-execution compiled \
  --output-analysis max \
  --output-pov-analysis max \
  --output pallets/network/src/weights.rs \
  --template ./.maintain/frame-weight-template.hbs
```

The fourteen weights affected by validator-only Overwatch ownership were regenerated with the
same settings: registration, hotkey update, removal, peer update, commit, reveal, stake add/remove,
collective removal, validator whitelist, and the four reward-settlement envelopes. These weights
include the authoritative `ValidatorOverwatchNodeId` reads and writes and no longer charge the
removed subnet-node diversification scan.

The rollover weight and four reward-settlement envelopes were regenerated again after adding the
bounded close-time settlement snapshot. Rollover now measures the maximum 64-node snapshot, while
settlement reads the matching post-removal snapshot instead of live membership, stake, or exponent
storage.

Nineteen weights were regenerated in one comma-selected run on 2026-08-27 after introducing locked
non-Overwatch TVL accounting: the three subnet-funding threshold consumers, five network unstake
paths, the Overwatch unstake path, the maximum-entry unbonding claim, all four public swap calls,
and the six homogeneous/mixed swap execution models. The run used the same 50-step, 20-repeat,
compiled-Wasm, `max` timing/PoV settings shown above and wrote a standalone subset before its
guarded method-region merge. The unstake fixtures merge into a maximum-capacity ledger, and the
claim fixture processes the maximum matured entry count. The generated storage metadata includes
`TotalNetworkUnbondingBalance` and `TotalQueuedSwapPrincipal`; removed unbonding and node-delegate
aggregates no longer appear. Only those nineteen generated method regions were merged, leaving the
other 203 methods byte-for-byte unchanged.

The resulting file records 50 steps and 20 repeats using compiled Wasm. The `max` timing and PoV
analyses select the larger built-in regression result and are deliberately conservative. Proof
recording and benchmark verification are not disabled.

Twelve weights were regenerated on 2026-08-28 for loop-free subnet removal and lazy owner-local
cleanup: subnet activation and the two public subnet-removal calls, `do_remove_subnet`,
`clean_validator_subnet_nodes`, `do_epoch_preliminaries`, the three subnet-node mutation calls,
node unstaking, validator node-allocation updates, and Overwatch peer updates. A subsequent
four-method run regenerated validator self-removal, collective node removal, node unstaking, and
validator allocation updates after narrowing validator cleanup to node registration and validator
self-removal only. That earlier removal model had `a/r/o` subnet-local components; its maximum
RocksDB ref-time reservation is approximately `888.5e9`, below the runtime's `1e12` hook ref-time
limit. The November deferred-cleanup model supersedes that removal weight. The validator cleaner uses a fixed maximum 512-node model and is never executed by the
consensus or collective removal paths.

Seven queued-swap execution weights were regenerated on 2026-08-30 after introducing non-blocking
rotation for mature items whose refunds cannot be recorded. The queue-rebuild benchmark measures
the all-rotated case using the same bounded per-ID pushes as production. The six homogeneous and
mixed execution envelopes were regenerated in the same 50-step, 20-repeat compiled-Wasm run with
proof recording and verification enabled. Only those seven generated method regions were merged.

## BABE randomness integration (2026-09-21)

Network now reads `Babe::Randomness` and `Babe::EpochStart` through
`pallet-randomness`. Election no longer reads the parent hash or includes the
election block in its random subject. The unused scalar random-number helpers
have been removed. The subsequent availability audit replaced the bounded
rejection sampler with full-hash modular reduction: 32 arithmetic steps with no
retry hashes and no exhaustion path for a nonempty pool.

The three election methods in each `WeightInfo` implementation retain their
previous measured reference time, read counts, and proof allowances. The old
randomness path read the parent hash, system block number, and an 81-hash buffer;
the replacement reads a 32-byte seed and the pair of epoch-start block numbers.
The new path has no additional storage operations for range reduction. The storage
annotations were updated to identify the BABE keys, while the larger existing
envelopes remain in place. This change is not a hardware benchmark regeneration;
regenerate these methods with the final candidate-commitment protocol and target
validator hardware before launch.

## Election-time attestor snapshots (2026-11-14)

Seven production methods in both weight implementations were regenerated using
compiled Wasm, 20 steps, 10 repeats, and `max` time/PoV analysis. Election combines
distinct-identity and nonlinear multi-node profiles with maximum-size ownership
and allocation records. The prior measured envelopes and all manual allowances
remain floors; the production `WeightInfo` interface is unchanged. All 226 trait
methods have exactly two implementations; the additional profile is measurement-only.

The follow-up slot-budget review corrected the election fixtures to exercise
general fractional powers rather than libm's `0.5` square-root shortcut. It added
maximum pending-set scan allowances and an observed precheck timing margin, and
selectively refreshed three production methods while preserving prior floors.
The installed maximum mandatory subnet-slot reservation at 512 nodes is now
469.012 ms and 10,868,091 proof bytes, below the unchanged 1-second/16-MiB allowance.
All five fresh verified capacity profiles passed from 64 through 512 nodes; the
full healthy hook peaked at 33.407109 ms in timing-only samples. The final-weight
pallet/benchmark suite passed 1,111 tests (one ignored), runtime production passed
14 tests, and generated runtime integrity passed. Real signed transfer, proposal,
attestation, and small Revive calls fit after conservative hook reservations,
including a modeled busy-Scheduler block.

An unresolved preexisting history-pruning issue prevents a blanket full-hook
budget guarantee: the pruning admission guard reserves fewer prefix reads than
it can later charge, and history cleanup has no proof-size allowance. Capacity
fixtures do not cover persisted retention backlogs. This finding is separate
from the measured snapshot/settlement paths and needs its own benchmark and
accounting correction.

See the [measurement audit](../../.maintain/election-snapshot-audit.md) for exact
commands, artifact paths, Wasm hashes, capacity measurements, extrinsic headroom,
merge safeguards, and the pruning finding.

## Consensus-specific node limits (2026-12-01)

`MaxAttestationSubnetNodes` (default 256) and `MaxMatrixSubnetNodes` (default 64)
replace the shared operational maximum and the Matrix algorithm's population fields.
`MinSubnetNodes` is shared, defaults to 3, and governance cannot lower it below 3.
The collective's `set_subnet_node_limits` validates and writes all three together.
Its existing weight envelope includes an additional database write and conservative
4 KiB proof allowance for the Matrix storage key. Subnet registration reserves two
additional reads and 8 KiB proof for mechanism-cap validation. Matrix slot reservation
includes the additional universal-minimum read. These are provisional additions,
not regenerated hardware measurements.

Queue maintenance reads the mechanism-specific cap using the already-loaded subnet
record in the slot path. The standalone queue helper charges one additional subnet
read; the final-write reservation test includes that read. Runtime encoding/weight
ceilings remain 512 shared nodes and 64 Matrix nodes. Operational reductions affect
admissions, without reducing the encoding bound for stored score rows or open rounds.
The research runner lifts `NetworkMaxMatrixSubnetNodesUpperBound` only in its isolated
runtime checkout; fixtures set `MaxMatrixSubnetNodes` to the tested population.

The owner mechanism-update call and its contract selector have been removed.

The independent collective setters `set_max_attestation_subnet_nodes` and
`set_max_matrix_subnet_nodes` each validate against the current shared minimum and
update only their own cap. They conservatively reuse the combined setter's weight
envelope plus one database read and 4 KiB proof for the minimum lookup. Separate
benchmark fixtures verify both operations; these allowances are not hardware calibration.
## Consensus mechanism isolation

Mechanism checks add bounded `SubnetsData` reads to owner updates, Attestation
submission/election/settlement/penalty helpers, Matrix settlement, and voluntary
node exit. Dispatch and hook reservations add the existing lifecycle read envelope;
the activation identity scan reserves the full bounded election envelope. The
direct operational helper selects the Matrix envelope for Matrix round opening.
Queue admission also reserves the actual subnet/lifecycle, population, and
mechanism-cap reads for every attempted admission. Bootstrap registration charges
the same helper envelope. The queue caller can no longer supply a mechanism.
These are conservative additions to existing measured weights, not new hardware
benchmark measurements. Benchmark smoke tests and the runtime capacity tests must
continue to cover these paths before reducing any reservation.


## Owner-controlled Matrix voting parameters (2026-12-07)

`MatrixParameters` retains the three collective scoring/timing fields. Its two
voting fields move to `MatrixVotingParameters`, stored separately in each round.
The combined encoded snapshot size is unchanged. Round opening now reads
`SubnetMatrixVotingParameters` and `MatrixVotingLimits` in addition to the global
algorithm configuration, and clamps the owner request to inclusive limits.
The conservative opening reservation adds two database reads and 8 KiB of proof
headroom. Subnet deletion clears one additional key; dispatch and maintenance
reservations add one write and 4 KiB of proof headroom. Both new configuration
calls use the existing conservative `matrix_admin_weight` allowance. Submission
and settlement arithmetic and their reservations are unchanged; this change does
not claim a new benchmark calibration.

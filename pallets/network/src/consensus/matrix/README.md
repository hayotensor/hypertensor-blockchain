# Matrix consensus

Matrix lets the admitted nodes in a subnet assess one another. Each eligible scorer
may score **any subset of other nodes in the round's target roster**. The chain
combines those assessments using frozen validator-delegate voting weights, then
calculates emissions and reputation.

**In plain language:** do useful work; if you also score peers, assess them accurately. Other
nodes' scores determine your received performance. Agreement with an independent,
stake-weighted reference determines your scoring accuracy. Performance and accuracy
together determine your share of the node reward budget. Accuracy also determines
whether your reputation goes up or down.

**Participation is node-based.** A Matrix subnet needs at least three admitted
nodes, but it has no minimum number or percentage of revealers, no revealed-stake
quorum, and no minimum number of validator identities. One validator may own all
the nodes. Any eligible nonempty revealed row is processed; absent nodes do not
invalidate the rows that arrived.

**Matrix does not currently slash stake.** Its consequences are lower emissions,
reputation decreases, and possible removal from the subnet. A reputation decrease
is not a token deduction. [Slashing and removal](#slashing-and-removal) explains
exactly what happens to membership and stake.

This guide describes the implementation in this checkout. Defaults can be changed;
use a round's stored snapshot when interpreting an actual result. Percentages in
examples are rounded for readability. Graphs are formula illustrations, not measured
network outcomes. The [capacity measurements](#capacity-measurements) are historical
benchmarks and predate the accuracy-based reputation and node-participation and partial-scoring updates.

## Contents

- [The main concepts](#the-main-concepts)
- [Algorithm parameters](#algorithm-parameters)
- [Who scores and who receives scores](#who-scores-and-who-receives-scores)
- [Where stake weight comes from](#where-stake-weight-comes-from)
- [A round from start to finish](#a-round-from-start-to-finish)
- [Submitting scores and commit/reveal encoding](#submitting-scores-and-commitreveal-encoding)
- [Participation and valid scores](#participation-and-valid-scores)
- [The scoring algorithm](#the-scoring-algorithm)
- [Worked example: from scores to emissions](#worked-example-from-scores-to-emissions)
- [Rewards and settlement](#rewards-and-settlement)
- [Accuracy-based reputation](#accuracy-based-reputation)
- [Other reputation changes](#other-reputation-changes)
- [Slashing and removal](#slashing-and-removal)
- [Pauses, invalid rounds, and cleanup](#pauses-invalid-rounds-and-cleanup)
- [Operating and inspecting a Matrix subnet](#operating-and-inspecting-a-matrix-subnet)
- [Properties and limitations](#properties-and-limitations)
- [Source map and reproducing the graphs](#source-map-and-reproducing-the-graphs)
- [Capacity measurements](#capacity-measurements)

## The main concepts

These quantities serve different purposes:

| Quantity | Simple explanation | What it controls |
| --- | --- | --- |
| Frozen voting weight `t_i` | How much influence node `i` has when scoring others | Weighted averages |
| Received performance `P_i` | How highly other nodes score node `i` | One component of its emission share; zero performance also affects reputation |
| Scoring accuracy `A_i` | How closely its assessments match the independent reference | The other emission component and the accuracy reputation curve |
| Final emission weight `W_i` | Its percentage of the node reward budget | Gross node-related emissions for the round |
| Reputation `R_i` | A persistent measure updated across qualifying rounds | Continued membership |

A high voting weight is not an automatic reward entitlement. A node with zero
voting weight can still earn emissions if it receives a usable peer assessment
and has a positive final emission weight. Submitting its own scores is optional. Conversely, a large-stake node can lose
reputation for inaccurate scoring.

```mermaid
flowchart TD
    S[Freeze roster, voting weights, and policy] --> C[Commit a score-row hash]
    C --> R[Reveal the original row and salt]
    R --> N[Validate partial row targets]
    N --> V{Valid round evidence?}
    V -->|No| F[Cancel; retain allocation; freeze reputation]
    V -->|Yes| Q{Any nonempty revealed rows?}
    Q -->|No| Z[NoScores; retain allocation; no behavioral reputation changes]
    Q -->|Yes, any turnout| P[Compute received performance]
    Q -->|Yes, any turnout| A[Compute scoring accuracy from other nodes]
    P --> G[Select assessed nodes, including workers who submit no row]
    G --> W[Normalize both factors, blend, and normalize final weights]
    A --> W
    W --> E[Allocate the node reward budget]
    A --> U[Update reputation where evidence exists]
    U --> M[Evaluate removal]
    M --> E
```

The diagram summarizes dependencies. In settlement, each node's reputation and
removal eligibility are resolved before its reward is credited. A node marked
for removal does not receive that round's node reward.

## Algorithm parameters

`MatrixParameters` contains only algorithm settings: accuracy/performance reward
blend (`accuracy_weight`), accuracy error threshold (`accuracy_error_threshold`),
and commit timing (`commit_phase_percentage`). The collective
updates network-wide `MatrixConfig` through `set_matrix_config(parameters)`.
Owners cannot change these settings. Updates write immediately; new rounds snapshot
the current value and open rounds keep their original parameters.

Mechanism-specific entry points reject the other mechanism before changing state.
This includes owner controls, proposal/attestation and commit/reveal calls, round
opening, settlement, and Attestation proposer penalties. Shared membership, stake,
service-reputation, and reward-credit helpers remain available to both mechanisms.
`tests/consensus_mechanism_gates.rs` covers these boundaries, including retained
foreign round records and removed subnets. `tests/registration_consensus.rs` checks
simultaneous Attestation and Matrix subnets with different caps through bootstrap
registration, active-subnet admission, and activation.

Reputation is separate: each owner sets a `MatrixReputation` for its subnet,
subject to collective `MatrixReputationLimits`. Voting parameters are also separate:
each owner sets `MatrixVotingParameters` within collective `MatrixVotingLimits`.
Each round freezes `parameters` for the algorithm, `voting` for the voting
transformations, and `reputation` for reputation behavior.

All proportions use Q18: `Q = 1_000_000_000_000_000_000` represents `100%`.
These are integer proportions, not token amounts. For example, `Q / 10` is 10%.

| Quantity | Default | Role in the algorithm |
| --- | --- | --- |
| Accuracy allocation | 50% | Accuracy's share of the emission blend; the remainder is performance |
| Error giving zero accuracy (`accuracy_error_threshold`, τ) | 0.5 | Absolute score error at which per-target quadratic accuracy reaches zero; `0 < τ <= 1` |
| Commit-phase percentage | 50% | Fraction of an epoch reserved for commits; both phases must contain at least one block |
| Validator node-count decay | 100% | `validator_node_count_decay` in `[0, Q]`; `Q` disables sibling-node decay |
| Validator stake-weight power | 100% | `validator_stake_weight_power` in `[0, Q]`; `Q` preserves linear stake and zero equalizes positive weights |

`MatrixPolicySnapshot` supplies minimum node reputation (default 10%), the two
service-reputation factors, minimum emission-weight threshold, minimum node count,
subnet reputation gain and reward splits. Voting
transformations are frozen separately in `MatrixVotingParameters`; accuracy reputation
rules are frozen in `MatrixReputation`. All remain immutable for the entire round.
`AttestationPolicySnapshot` and its reader are separate. Matrix does not read
Attestation's dedicated quorum, proposer-reward or slash settings. The two service factors come from `SubnetMatrixServiceReputationFactors`;
Attestation inclusion recovery, participation penalties, and probation policy are excluded from Matrix's snapshot.

To change τ, submit `set_matrix_config(parameters)` with `accuracy_error_threshold`
set to the desired Q18 value, together with the other Matrix parameters. The default
0.5 is `500_000_000_000_000_000`. This uses `SuperMajorityCollectiveOrigin` (4/5
collective approval in this runtime); ordinary signed accounts cannot update it.
Zero and values above Q are rejected. An update affects newly opened rounds only.

## Who scores and who receives scores

**Scoring is optional, and each submitted row can cover any subset of targets.** A node
does not score itself, and every node in the frozen roster can submit rows.
Workers may earn through received performance alone. All Matrix nodes use the
same reputation and reward rules from their first eligible round.

Matrix has one admitted node state, with no queue, probation, or promotion.
During subnet registration, bootstrap nodes are fully admitted immediately.
Once the subnet is active, new nodes occupy admitted capacity immediately and
can score, receive scores, and earn rewards starting in the next subnet-local
epoch. The current round's roster stays frozen. When an active subnet is full,
registration replaces the unprotected live node with the lowest final reward
`weight` in the immediately preceding subnet epoch's `MatrixResults`; ties use
the lowest node ID. Removal and registration are one transaction: any failure
restores the old node, balances, indexes, counters, and events. The removed node
keeps its stake and ownership record for withdrawal.

Only nodes with a recorded previous-epoch weight are candidates. A valid
`NoScores` result records zero weights, so those nodes tie by ID. Missing or
cancelled previous results return `MatrixPreviousEpochWeightsUnavailable`;
older results are never substituted. If no live candidate is outside immunity,
registration returns `NoMatrixNodeEligibleForReplacement`. Registration below
capacity needs no previous result. Bootstrap subnets at capacity still return
`MaxSubnetNodes`. That error also applies when a lowered cap is below the existing
population: one registration cannot evict multiple nodes.

Shared node storage represents every Matrix node as `Active` for membership
bookkeeping; `classification.start_epoch` records its first eligible epoch.
Matrix nodes never enter `SubnetNodeElectionSlots` or `NodeElectionSlotIndex` and
do not contribute to `TotalSubnetElectableNodes` or `TotalElectableNodes`.
Subnet health checks use `TotalAdmittedSubnetNodes` for Matrix.
Matrix round snapshots store only `MatrixNode { id, validator_id }` and do not
use node classifications or Attestation election membership to select scorers.

| Node status at snapshot | Can commit/reveal? | Included as a target? | Can receive node-related emissions for this round? |
| --- | --- | --- | --- |
| Admitted and epoch-eligible | Yes, with its effective hotkey | Yes, optionally selected by other scorers | Yes, if another positive-weight node assesses it and it ends settlement eligible with a positive weight |
| Quarantined or pending removal | No | Excluded when the round opens | No |

To submit scores, a node must be in the frozen, node-ID-sorted `nodes` roster.
Each entry records its validator ID for authorization and stake allocation; no
separate identity map is stored and distinct validators are not required.
Both mechanisms use the shared `MinSubnetNodes`, default
**3 admitted nodes**. Population limits are separate from `MatrixParameters`:

| Storage | Default | Applies to |
| --- | ---: | --- |
| `MinSubnetNodes` | 3 | Registration requirements and activation for both mechanisms; Matrix round opening |
| `MaxAttestationSubnetNodes` | 256 | Admitted Active and Probation nodes in Attestation subnets |
| `MaxMatrixSubnetNodes` | 128 | Admitted nodes in Matrix subnets |

Settlement validates that the frozen roster is strictly ordered with unique node
IDs, then checks that frozen voting-weight keys exactly match those IDs, including
zero-weight participants. Every immune node and revealed scorer must belong to
the roster. Gaps in node IDs are valid. These checks use the round snapshot;
they do not replace it with current membership.

Opening reads pending admitted-node removals once and filters admitted nodes by
removal status and first eligible epoch. Each commit and reveal checks
the submitting node against those current removals directly. Quarantine is live:
a node marked for removal after committing cannot reveal while that marker remains,
even though its round snapshot and roster hash stay frozen.

The supermajority collective calls `set_subnet_node_limits(min, max_attestation,
max_matrix)` to update these atomically. It can also update one cap through
`set_max_attestation_subnet_nodes(value)` or `set_max_matrix_subnet_nodes(value)`,
preserving the shared minimum and the other cap. These individual calls emit
`MaxAttestationSubnetNodesUpdated` or `MaxMatrixSubnetNodesUpdated` with the new value.
All three calls require 4/5 collective approval in this runtime.
The minimum must be at least 3 and no
greater than either maximum. Bootstrap registration and immediate Matrix admission
consult only the subnet's own mechanism cap. Attestation retains its separate queue limit.
The consensus mechanism is permanent from registration; there is no setter.

Lowering a maximum blocks further admissions without evicting existing nodes or
invalidating their rounds. Raising the minimum applies to activation and future
rounds; an already-open round can still reveal and settle. Runtime encoding and
weight ceilings bound the configurable maxima: 512 for Attestation and 128 for Matrix.
`MatrixScores<T>` uses the stable runtime ceiling, so changing admission storage
cannot make existing rows undecodable or change a committed score vector.

With `N` targets, each eligible scorer can submit from `0` to `N - 1`
entries. The maximum matrix contains `N × (N - 1)` scores, but full coverage is
not required. Different sectors can score different target sets.

A node's effective hotkey is its node-specific override, if present, otherwise
its validator identity's hotkey. Hotkey rotation does not reset a commitment:
the new effective hotkey can reveal the already-committed row.

## Where stake weight comes from

**Simple explanation:** a validator has a delegate-stake pool and allocates a
percentage of its voting influence to each node it owns. Matrix freezes the
resulting node weights at the start of the round.

Both mechanisms call `snapshot_consensus_voting_weights` in the shared
[`consensus/voting.rs`](../voting.rs) module. Matrix supplies its frozen
`MatrixVotingParameters`; Attestation supplies its `AttestationPolicySnapshot`.
The Matrix subnet owner sets `validator_node_count_decay` and
`validator_stake_weight_power` together through
`owner_set_matrix_voting_parameters(subnet_id, parameters)`. Both default to `Q`.
The exact current owner must sign, the subnet must use Matrix, and the network
must be unpaused. Updates immediately write `SubnetMatrixVotingParameters(subnet_id)`
and emit `MatrixVotingParametersUpdated`; they have no pending schedule or cooldown.
Open rounds retain their `voting` and `stake` snapshots.

The supermajority collective sets inclusive per-field limits through
`set_matrix_voting_bounds(MatrixVotingBounds { min, max })`, which writes
`MatrixVotingLimits` and emits `MatrixVotingBoundsUpdated`. Each field defaults to
`[0, Q]`; limits must satisfy `0 <= min <= max <= Q`. Equal endpoints fix a field
to one value. Owner requests outside the current limits are rejected. New rounds
clamp existing requests and compiled defaults to current limits without scanning
or rewriting subnets. Requested storage is retained, so widening limits can make
an earlier requested value effective again. `matrix_voting_parameters(subnet_id)`
and subnet-info voting fields report these effective values. The Attestation
owner settings and bounds do not affect Matrix. Deleting a subnet removes its
requested voting parameters.

With the default transformations:

```text
node voting weight = floor(validator delegate balance × node allocation / Q)
```

For example, a validator delegate balance of 1,000 TENSOR and an allocation of
25% to `(subnet_id, node_id)` gives that node an allocated weight equivalent to
250 TENSOR before any configured transformations. A 10% allocation gives 100.
**This allocation assigns voting influence; it does not transfer tokens.**

Removal, including automatic Matrix replacement, leaves the other nodes' allocations
unchanged. The removed share stays unused until the validator coldkey reallocates it.
If a validator has no remaining nodes, its next registration starts at 100%.

| Stake position | Used directly as Matrix voting weight? |
| --- | --- |
| Validator delegate stake, allocated to this node | Yes, through the shared transformation and snapshot |
| Direct node stake | No |
| Subnet delegate pool | No; it has separate subnet-funding and reward-allocation roles |

### Optional transformations

The shared helper can apply two transformations. Using 0–1
notation for their settings:

1. **Node-count decay:** allocated weight is divided by `n^(1 - c)` when applicable,
   where `c` is `MatrixVotingParameters.validator_node_count_decay` and `n` is the validator's
   node count in this subnet, at least the number included in the snapshot.
   Default `c = 1` means no decay. This discourages concentrating many nodes under
   one identity when decay is enabled.
2. **Stake-weight power:** for positive decayed weights, a setting `p < 1` transforms
   the share of total decayed weight approximately as `Q × share^p`. Default
   `p = 1` preserves the decayed raw weights. `p = 0` gives equal transformed
   weight to positive-weight nodes; zero-weight nodes stay zero.

The shared helper defines floating-point conversion and integer rounding for
these optional transformations. If raw weight totals exceed `u128`, it rescales
with full-width arithmetic. The snapshot's actual weights and total are authoritative;
the formulas above explain the policy rather than replace its implementation.
Matrix's subsequent reward-share normalization, averages, accuracy, and reputation-rate
arithmetic use integers and U256 intermediates.

Stake, allocations, and membership can change after the snapshot, but those
changes cannot alter the current round's voting weights. They affect later rounds.

## A round from start to finish

### What is frozen

At the assigned subnet slot, the previous local round settles and the next round
opens before optional cleanup and registration-burn maintenance. A new snapshot records:

- Ordered admitted nodes and their validator identities.
- Frozen voting weights for every roster node, including zeros.
- The original total voting weight.
- Reward splits, reputation policy, and stake transformations.
- Matrix emission and reputation settings, without Attestation quorum or probation fields.
- Commit, reveal, and end block boundaries.

Activation must first reach the existing consensus-eligibility epoch. Registering
or activating a subnet does not make an arbitrary current block a commit window.

### Commit, reveal, settle

For a round starting at block `B`, with epoch length `L >= 2`, let
`C = floor(L × commit_phase_percentage / Q)`. Configuration requires `0 < C < L`:

| Phase | Allowed blocks | Action |
| --- | --- | --- |
| Commit | `B <= block < B + C` | Submit the hash of the chosen partial list and salt |
| Reveal | `B + C <= block < B + L` | Submit that same raw row and salt |
| Settle | At the next assigned slot, `B + L` | Validate evidence, calculate outcomes, update reputation, and settle rewards |

For a 20-block round with the default 50% commit phase:

```text
Block offset     0                 10                 20
                 |-----------------|------------------|
Phase            COMMIT            REVEAL             SETTLE + OPEN NEXT
                 offsets 0–9       offsets 10–19
Snapshot         frozen here                           new snapshot here
```

The reveal-boundary block is already too late to commit. The end-boundary block
is already too late to reveal. At that block, newly opened-round commits may
follow the hook in the same block. Use `MatrixRounds` boundaries and the subnet's
slot, not a wall-clock timer or an unoffset global epoch number.

## Submitting scores and commit/reveal encoding

### Why use a commitment?

**Simple explanation:** seal your answer first; show it after everyone else's
commit window has closed. A node cannot inspect current-round revealed rows and
then submit a new commitment for that round.

A commitment is not a score submission by itself. A successful reveal is required
for scoring influence and accuracy; received-performance rewards do not require
your own reveal. The chain checks that the
revealed bytes match the previously committed bytes.

### Construct a partial score list

Build a strictly node-ID-ordered vector of `{ subnet_node_id: u32, score: u128 }`
containing the targets you assessed. Every listed target must belong to
`round.nodes` and differ from your own node. Self entries, duplicate IDs, unknown
IDs and out-of-order entries are rejected. Omitted targets are
allowed. An empty list is also valid and records an abstention.

Each score may use the **full unsigned `u128` range**, from zero through
`340282366920938463463374607431768211455`. Scores need not sum to Q or fit within
0–Q. The runtime stores the submitted integers unchanged; there is no per-row
rescaling. Reward shares are normalized to Q18 later.

This input-range change does not change the scoring formulas. Accuracy still uses
raw score differences against the configured error threshold, so changing score
units can change accuracy and reputation. Full-width input support establishes
arithmetic safety; it does not make the existing calculation independent of scale.

Choose a fresh secret 32-byte salt. Persist the exact score list, salt, subnet ID,
round epoch, and node ID until the reveal is confirmed. The commitment binds the
exact list, including which targets are omitted and which receive explicit zeros.
Do not rewrite the list between committing and revealing.

### Exact encoding

The commitment is `T::Hashing::hash_of` of this SCALE tuple:

```text
(fixed_bytes("matrix/scores/v1"), subnet_id: u32, subnet_epoch: u32,
 subnet_node_id: u32, roster_hash: T::Hash,
 scores: Vec<SubnetNodeConsensusData>, salt: [u8; 32])
```

`round.roster_hash` is computed once as `T::Hashing::hash_of(round.nodes)` after
sorting the roster when the round opens. Each `MatrixNode` encodes its `id: u32`
followed by `validator_id: u32`, with no classification or epoch field. It is stored alongside `nodes` in
`MatrixRounds(subnet_id, subnet_epoch)` and remains immutable for that round.
Reveals reuse this stored hash; later membership changes or new rounds do not
replace it. Off-chain clients may read it directly or independently derive the
same value from the frozen roster. The commitment encoding and bytes are
identical either way. Decode the round using current runtime metadata, which
includes the `roster_hash` field.

The tag and salt are fixed arrays without length
prefixes; the score vector has the normal SCALE compact length prefix.
`Pallet::matrix_commitment` is the canonical helper. The bundled runtime uses
Blake2b-256. Solidity ABI encoding and Keccak do not produce this commitment.

Encoding test vector:

| Input | Value |
| --- | --- |
| Subnet / epoch / scorer | `7 / 11 / 1` |
| Roster `(node_id, validator_id)` | `(1,1), (2,2), (3,3)` |
| SCALE-encoded roster | `0c010000000100000002000000020000000300000003000000` |
| Raw scores | `(2,5), (3,10)` |
| Salt | Byte `0x42` repeated 32 times |
| Roster hash | `573f429f0bc8f1b5a8a4cf7b5f5eb0c6dd00d2eefd01221efe7462c68db98ce9` |
| Commitment | `8dc18f2d3e8cc8ee7b0519c1a652ce69aab04c537420031f4d1bf8203b859c44` |

The scores in this encoding test are literal integers, not 5% and 10%.

The effective hotkey submits:

```text
commit_matrix_scores(subnet_id, subnet_epoch, subnet_node_id, commitment)
reveal_matrix_scores(subnet_id, subnet_epoch, subnet_node_id, scores, salt)
```

Each node gets one successful commitment and one successful reveal per round.
A commitment cannot be replaced. Invalid attempts write no score/commitment state
and may be retried while the relevant phase remains open. A wrong commitment may
make a matching valid reveal impossible; it is not repairable by committing again.
Successful native commit/reveal calls waive their transaction fee; failures pay
normal fees, and execution through a precompile still costs gas.

### Absolute scores, omissions, and abstention

| Submission | Meaning |
| --- | --- |
| `(target, 0.7)` | An assessment of 0.7 on the subnet's common scale |
| `(target, 0)` | An explicit negative assessment; its voting weight enters that target's average |
| Target omitted | No assessment; contributes neither score nor denominator weight for that target |
| Empty list | Abstention; no voting influence or accuracy |
| Nonempty list containing only zeros | Valid assessments, not an abstention; can also supply zero-valued accuracy references |

Missing a reveal or submitting an empty list carries no automatic reputation
penalty: scoring others is optional. Those nodes can still earn performance
rewards from assessments they receive.

## Participation and valid scores

**The subnet population and the number of submissions are separate things.**
At least three admitted, non-quarantined nodes must be available when a round
opens. Once it opens, a nonempty revealed row is usable without waiting for any
other node. The algorithm never asks how many distinct validators submitted.

| Revealed rows | Outcome | How the algorithm handles it |
| --- | --- | --- |
| 2 of 64 eligible nodes | `Accepted` | Use those two rows with frozen node weights; assessed workers can earn performance rewards without submitting |
| 1 eligible node | `Accepted` | Its assessments of other nodes count; there is no external assessment or accuracy reference for the lone revealer |
| All nodes belong to one validator | `Accepted` if at least one nonempty row arrives | Each node submits separately and uses its allocated voting weight |
| Nonempty rows, but every revealer has zero voting weight | `Accepted` | Rows are valid but contribute zero weighted influence; all final weights are zero |
| No reveals, or only empty-list abstentions | `NoScores` | Retain the scheduled allocation; no behavioral reputation changes |
| Invalid stored evidence or a round invalidated by resume | `Cancelled` | Retain the allocation without rewards or reputation changes |

Missing rows contribute neither scores nor voting weight to the averages. Their
stake does not dilute the scores of the nodes that revealed. A small fraction of
the original frozen stake can therefore determine the result for that round.
Commit/reveal deadlines, sorted subsets, score bounds, authorization, and self-score exclusion
still apply to every submission.

**Acceptance does not guarantee a positive reward.** With one revealer, nobody
has assessed that node and nobody can supply its scoring reference. Its performance,
accuracy, and final emission weight are zero. The chain does not invent a self-score
or equal-share fallback. Its reputation stays unchanged because missing external
evidence is not a negative assessment. The other admitted nodes can receive
performance rewards from its assessments without revealing scores themselves.
An explicit zero received performance or low final weight can still trigger its
separate reputation penalty when weighted assessments exist.

With two revealers, each can assess the other and supply an accuracy reference
for any targets they both assess. A target without another positive-weight
assessment is **excluded from the accuracy comparison**, not assigned a zero
reference. An actual weighted average of zero is a usable reference. With no
comparable targets, accuracy is unavailable and there is no accuracy reputation
adjustment. Disjoint sectors do not invalidate a round.

Accuracy reputation changes require a usable reference, not a participation quota.
Scoring is optional, so Matrix does not apply the shared
Attestation non-participation reputation penalty. A valid nonempty row with zero
voting weight contributes no influence to other nodes' assessments.

## The scoring algorithm

### 1. Preserve absolute assessments and missing entries

Write `q_ij` for node `i`'s submitted u128 score of target `j`. It exists only if
that target appears in the list. Scores can reach `u128::MAX`; row sums have
no role in the calculation. Scores in different sectors must use the same
subnet-defined scale.

Let `V` be the roster nodes with nonempty reveals, `t_i` their frozen
voting weights, and `S_j = {i in V: i explicitly assessed j}`. Self-scoring is
forbidden, so `j` cannot belong to `S_j`.

### 2. Calculate received performance

For target `j`:

```text
D_j = sum(i in S_j, t_i)
P_j = floor(sum(i in S_j, t_i × q_ij) / D_j), when D_j > 0
has_received_assessment_j = (D_j > 0)
```

If `D_j = 0`, record performance zero and `has_received_assessment = false`.
A zero-weight scorer cannot alone create a usable weighted assessment.

**Simple explanation:** average only the scores actually received by this target,
using the frozen influence of the nodes that supplied them. The rest of the
subnet does not dilute that average. The same calculation applies to every target.

- One positive-weight assessor giving `0.7` produces `P_j = 0.7`, even if the
  other eight possible assessors in a 10-node roster submit nothing for that target.
- Weights `1,000` and `500`, with scores `0.05` and `0.2`, produce
  `(1,000 × 0.05 + 500 × 0.2) / 1,500 = 0.1`.
- If the second scorer omits the target, its average is `0.05`. If it explicitly
  gives zero instead, the average becomes approximately `0.0333333`.

### 3. Build an independent reference for each assessed target

To judge scorer `i`, remove **only its own contribution** from each target it
assessed. Other nodes owned by the same validator remain included.

```text
E_ij = S_j excluding i
D_ij = sum(k in E_ij, t_k)
r_ij = floor(sum(k in E_ij, t_k × q_kj) / D_ij), when D_ij > 0
C_i  = {j in i's submitted targets: D_ij > 0}
```

`C_i` is the set of comparable targets. Missing references are excluded; explicit
zero references remain. References stay in the submitted score units and are not
renormalized across targets. Unrelated assessments in another sector cannot
change this target's reference.

**Why exclude the scorer's row?** A node must not determine its own accuracy
reference. Here, “independent” means independent of that node's submission, not
independent ownership or proof against collusion.

### 4. Measure accuracy over comparable targets

When `C_i` is nonempty, apply the quadratic curve to **each target's absolute error**,
then average the resulting qualities. In Q18 integer arithmetic:

```text
τ    = accuracy_error_threshold
e_ij = abs(q_ij - r_ij)
a_ij = 0,                                      if e_ij >= τ
a_ij = floor(Q × (τ² - e_ij²) / τ²),            otherwise
A_i  = floor(sum(j in C_i, a_ij) / count(C_i))
```

In ordinary decimal units, the per-target formula is `max(0, 1 - (error / τ)²)`.
Each comparable target contributes equally to the scorer's accuracy, while its
reference is stake-weighted. Targets at or beyond τ contribute zero and still
count in the mean. Curving the mean error instead would give different results.
There is no soft knee or tail. The runtime squares τ once per calculation and
uses integer multiplication and division, with no floating point or exponentiation.

With the default τ of 0.5:

| Submitted comparable scores | Independent references | Absolute errors | Accuracy |
| --- | --- | ---: | ---: |
| `(0.7)` | `(0.7)` | 0 | 100% |
| `(0.7)` | `(0.5)` | 0.2 | 84% |
| `(0.8, 0.2)` | `(0.5, 0.5)` | 0.3, 0.3 | 64% |
| `(0.5)` | `(0)` | 0.5 | 0% |
| `(0, 0.6)` | `(0, 0)` | 0, 0.6 | 50% |
| `(1, 1)` | `(0, 0)` | 1, 1 | 0% |

Lowering τ makes the curve stricter. For example, error 0.185 gives 86.31%
accuracy at τ=0.5, but zero at τ=0.1. This parameter is an absolute score gap,
not an error relative to the reference value. Raw accuracy is subsequently
normalized across eligible nodes to form the accuracy contribution to weights.

With no comparable targets, record `accuracy = 0` and
`has_accuracy_reference = false`; no accuracy reputation gain or loss applies.
A node whose comparable targets all have errors at or beyond τ instead has
`has_accuracy_reference = true` and accuracy zero, so the loss curve applies.

There is **no coverage multiplier or penalty for omitted targets**. A node that
scores one target perfectly can have the same accuracy as one that scores ten
perfectly. This supports sectors without requiring everyone to assess everyone.
It also means accuracy measures agreement on assessed work, not scoring volume.

For example, in a 10-node roster, node A can receive scores from the other nine
nodes while scoring only B. A's performance uses its nine incoming assessments.
Its accuracy uses only B, provided another positive-weight node also assessed B.
Those two factors then determine A's reward weight.

```mermaid
flowchart LR
    A[Scorer A: weight 1000] -->|target X: 0.05| X[Worker X: average 0.10]
    B[Scorer B: weight 500] -->|target X: 0.20| X
    A -->|target Y: 0.70| Y[Worker Y: average 0.70]
    C[Scorer C: another sector] -->|target Z: 0.90| Z[Worker Z: average 0.90]
```

There are no implicit edges. B's omission of Y contributes no vote to Y. C's
assessment of Z affects neither X nor Y. X, Y, and Z can earn performance rewards
without submitting their own scores.

### 5. Combine accuracy and performance into emission weights

First form the reward cohort `E`: target nodes that received an assessment
from at least one other node with positive frozen voting weight.
A node does **not** need to submit scores to join `E`. Newcomers can earn rewards
in their first eligible round.

Normalize accuracy and performance **separately across `E`**, then blend:

```text
E     = {i in the roster: D_i > 0}
A_i   = 0 for nodes without a usable accuracy reference
A_hat = normalize_to_Q18({A_i: i in E})
P_hat = normalize_to_Q18({P_i: i in E})
C_i   = accuracy_weight × A_hat_i + (Q - accuracy_weight) × P_hat_i
W     = normalize_to_Q18(C), with W_i = 0 outside E
```

At the default 50/50 blend, half the blend comes from normalized accuracy and
half from normalized performance. The final normalization makes positive total
weights sum to Q. Final weights are not multiplied by node stake again. Matrix applies no additional
per-node emission-weight cap beyond this normalization to 100%.

Each normalization uses largest remainders: assign `floor(value × Q / total)`
first, then distribute leftover units by descending fractional remainder, breaking
ties by ascending node ID. This makes every positive factor sum exactly to Q.
Only reward shares are normalized; submitted scores and accuracy references are not.

A factor whose total is zero contributes zero. If only one configured factor has
positive values, that surviving factor receives the full normalized allocation.
An explicitly disabled factor cannot revive the other factor's zero allocation.
If all combined values are zero, every final weight is zero.

A worker that submits no row, or abstains, has no accuracy component but can
receive performance rewards. If no eligible accuracy exists and performance is
enabled, the performance shares normalize to the full node reward allocation.
A 100% accuracy allocation explicitly disables performance rewards, so workers
without scoring accuracy receive zero under that setting.

**An assessment of zero and no assessment are different.** An explicit zero in
another positive-weight nonempty row satisfies the assessment requirement.
Such a node can still earn through its own accuracy; the zero-performance
reputation penalty can apply separately. With no usable external assessment,
`has_received_assessment` is false and the node receives no reward from either
component. Zero-voting-weight rows and empty abstentions do not supply an
assessment for this purpose. A nonempty zero-only row does supply assessments.

| Node behavior | Received assessment | Eligible reward components |
| --- | --- | --- |
| Performs work but submits no scores | Yes | Performance only |
| Submits a nonempty score row | Yes, including explicit zero | Performance and accuracy, where nonzero and enabled |
| Submits scores or remains silent | None | Neither |

For example, one node scores two workers 0.25 and 0.75. If those workers submit
nothing, they receive 25% and 75% of the node reward allocation when the performance
component is enabled. The scorer receives nothing because nobody assessed it.
The subnet's off-chain protocol determines which work merits each score. Commit/reveal
binds submissions to the round; it does not establish the truth of the underlying work.

### Arithmetic bounds and node count

Scoring prepares temporary roster indexes during settlement. Weighted totals and
node metrics use vectors aligned with the frozen roster; each submitted target
has one cached `u32` position reused for accuracy calculation. Original score
rows are borrowed, and omitted targets need no cache entry. The cache is released
before reward normalization, which also uses vectors and preserves ascending
node-ID tie-breaking. The final result retains its node-ID-keyed map.

This preparation adds no work to commit/reveal and changes no stored encoding.
For `E` submitted score entries, the target-index buffer occupies `4 × E` bytes:
65,024 bytes for 128 complete rows, or 1,024 bytes when each of 128 nodes scores
two targets. Other temporary vectors grow with roster size. These buffer sizes
are separate from total allocator overhead and the memory used by loaded rows.

Let `M = u128::MAX`, `Q = 10^18`, and `N` be the number of nodes. Settlement verifies
that all voting weights sum to a stored u128 total and that each row lists a target
at most once. Consequently:

| Operation | Upper bound | Arithmetic type |
| --- | --- | --- |
| Weighted score column | `M × total_voting_weight <= M²` | U256 |
| Received performance or independent reference | `M` after division | u128 |
| Sum of performance values during normalization | `N × M` | U256 |
| Performance normalization numerator | `M × Q` | U256 |
| Accuracy numerator; final blend normalization numerator | `Q³` | U256 |
| Per-scorer sum of target qualities | `(N - 1) × Q` | u128 |

An error is squared only when it is below the validated threshold `τ <= Q`.
All these bounds fit at 128 nodes and even at the u32 node-ID population limit.
There is **no arithmetic-overflow node count within the representable roster**
while the aggregate voting-weight invariant holds. The production cap is 128;
memory and execution cost impose separate limits.

Ignoring representation and memory limits, the first count-dependent scoring
accumulator bound is `quality_sum` at `floor(M / Q) + 1` perfect
comparable targets, requiring at least **340282366920938463465 nodes**. This is a
closed-form bound, not a supported or practically executable subnet size.
Without the aggregate voting-weight validation, just two assessors each supplying
maximum stake and maximum score could overflow a weighted column. Such snapshots
are rejected before scoring.

Tests cover full-width commits, reveals and settlement at the 128-node cap; every
population from 3 through 128; arithmetic-only simulations at 65, 128, 256 and 512;
near-maximum score differences; malformed aggregate stake; and the closed-form
bounds above. These tests do not authorize increasing the production node cap.

## Worked example: from scores to emissions

Assume three admitted nodes with the voting weights below. Their validator
ownership can be the same or different. All three reveal, and their frozen voting
weights are `A = 50`, `B = 30`, `C = 20`.
These absolute scores are shown as readable decimals (multiply by Q to encode):

| Scorer | Score for A | Score for B | Score for C | Frozen voting weight |
| --- | ---: | ---: | ---: | ---: |
| A | Self: omitted | 0.8 | 0.2 | 50 |
| B | 0.6 | Self: omitted | 0.4 | 30 |
| C | 0.2 | 0.8 | Self: omitted | 20 |

![Absolute three-node scoring matrix. A scores B 80% and C 20%; B scores A 60% and C 40%; C scores A 20% and B 80%.](figures/score-matrix.svg)

The diagonal is **excluded**, not a zero-valued self-vote in an average.

For A, only B and C contribute to received performance:

```text
P_A = (30 × 60% + 20 × 20%) / (30 + 20) = 44%
P_B = (50 × 80% + 20 × 80%) / (50 + 20) = 80%
P_C = (50 × 20% + 30 × 40%) / (50 + 30) = 27.5%
```

To judge A's scoring, exclude A's own row. For target B, C supplies 80%; for
target C, B supplies 40%. The reference is `(80%, 40%)`, without rescaling.
A submitted `(80%, 20%)`, giving absolute errors `(0, 0.2)`. At τ=0.5 the
per-target qualities are `100%` and `84%`, so its accuracy is `92%`.

Perform the same calculation for B and C, normalize each factor over the three
participants, and apply the default blend:

| Node | Received performance | Accuracy | Normalized performance share | Normalized accuracy share | Final emission share |
| --- | ---: | ---: | ---: | ---: | ---: |
| A | 44.00% | 92.0000% | 29.0429% | 41.8182% | **35.4305%** |
| B | 80.00% | 60.0000% | 52.8053% | 27.2727% | **40.0390%** |
| C | 27.50% | 68.0000% | 18.1518% | 30.9091% | **24.5305%** |

![Accuracy and performance shares normalized independently, followed by their 50/50 blend into final emission weights.](figures/emission-weights.svg)

For a **node reward budget** of 1,000 TENSOR, gross node-related allocations are
approximately `354.3054`, `400.3900`, and `245.3045` TENSOR. This budget is after
the shared owner/subnet-delegate split; it is not necessarily the subnet's entire
allocation. Individual allocations then use the existing validator delegate and
beneficiary splits. Actual amounts are calculated in atomic units and rounded down.

The final weight is a relative reward share. Raw accuracy is a different quantity:
The peer medians for A, B, and C are 64%, 80%, and 76%, so their loss cutoffs
are 54%, 70%, and 66%. All three gain cutoffs are 90%. A's 92% raw accuracy earns
a 1% reputation gain; B's 60% produces an accuracy loss of approximately 1.4286%;
C's 68% falls in the neutral band and leaves its reputation unchanged.
These rates precede service penalties and the total-loss cap. Reputation uses raw
quadratic accuracy, not the normalized accuracy share or final emission weight.

## Rewards and settlement

**Simple explanation:** Matrix decides how the subnet's node budget is divided.
The shared reward system decides how that budget is funded and where each
allocation is credited.

```mermaid
flowchart TD
    B[Scheduled subnet allocation] --> S[Shared reward split]
    C[Eligible capacitor supplement] --> S
    S --> O[Subnet owner]
    S --> D[Subnet delegate pool]
    S --> N[Node reward budget]
    N --> W[Multiply each eligible node's final weight by the budget]
    W --> V[Existing validator delegate and beneficiary allocations]
    W --> R[Remaining node reward credited to direct node stake]
```

For each eligible node:

```text
gross_node_allocation = floor(W_i × RewardsData.subnet_node_rewards / Q)
```

Matrix has no elected proposer, proposer base reward, or attestation timing
multiplier. It reuses `RewardsData`, reward destinations, node-stake crediting,
validator pool/beneficiary splits, and the shared retry system. A pool without
user-circulating shares is not credited as though it had delegates. See
[the reward contract](../../../REWARDS.md) for the complete shared accounting.

### Failed rounds and the capacitor

A `NoScores` or `Cancelled` round retains its recorded scheduled subnet allocation
in `SubnetRewardCapacitor`, with no rewards. `NoScores` leaves behavioral
reputation unchanged because no weighted assessments exist. `Cancelled` freezes all reputation updates. The stored balance
saturates at `u128::MAX`.

An accepted round with positive node weights and a positive scheduled allocation
can release a supplement:

```text
supplement = min(
    stored capacitor balance,
    scheduled subnet allocation × release percentage,
    remaining representable reward-budget capacity
)
```

The release percentage defaults to 10%. With a scheduled allocation of 10 TENSOR
and 100 TENSOR stored, the supplement is 1 TENSOR, not 10 TENSOR. The combined budget
uses the round's reward split. Zero node weights or a zero allocation do not release
the capacitor. Owner and subnet-delegate credits are otherwise independent of
individual node weights.

### Exact-once outcomes and failed credits

Settlement marks the round complete before performing credits. Repeating settlement
does not repeat rewards or reputation changes. If a credit fails, the failed operation
is retained for the shared bounded retry process with its original destinations and
pool generations; it does not require re-running the consensus round.

A node quarantined or removed after revealing keeps its historical assessment in
the matrix, but its payment is withheld. A node outside its immunity period that
falls below minimum reputation during settlement is also excluded from its node reward. Withheld percentages are
not redistributed to peers. Atomic rounding dust is not issued.

## Accuracy-based reputation

### Peer comparison and accuracy tolerance

Matrix nodes use their raw quadratic scoring accuracy, not their normalized
reward share. Accuracy losses begin only when a node falls more than the configured
absolute tolerance below the median accuracy of its peers. The default tolerance
is **10 percentage points**: a peer median of 30% gives a loss cutoff of 20%.
There is no absolute minimum accuracy for avoiding losses. Equal low accuracies,
including genuine zeros, cause no accuracy-related reputation change.

Gains have a separate threshold: the greatest of the configured minimum gain
accuracy (default **90%**), **95%** of the peer median, and the loss cutoff.
Keeping the gain threshold at least as high as the loss cutoff prevents overlap
under any valid configuration. Low accuracy alone never earns a gain just because
all peers also have low accuracy. The interval between cutoffs is neutral.

The benchmark includes every snapshotted scorer with a usable independent
accuracy reference. Each node counts once, regardless of voting stake or validator
ownership. Genuine zero accuracy counts; missing references and abstentions do not.
Receiving assessments or earning a reward is not required to join the benchmark.
There is no additional target-overlap or scoring-volume requirement.

Exclude the node itself when taking its peer median. For an even peer count, average
the two middle values and round down. With no peers, the loss cutoff is zero and
the gain threshold is the configured minimum gain accuracy. Sort the evidence once
and compute all thresholds before changing any reputation. Live removals, missing
reputation entries, and below-minimum reputations do not rewrite the frozen
benchmark, although those nodes cannot receive recovery.

### Linear gains and losses

In 0–1 notation, let `A` be raw accuracy, `B` the other scorers' median accuracy
(zero when unavailable), `d` the absolute tolerance, `a_gain` the minimum gain
accuracy, `c` the gain peer factor, `G` the maximum gain, `D` the maximum loss,
and `R_start` the reputation at the beginning of this round's adjustment:

```text
L = max(0, B - d)
H = max(a_gain, c × B, L)

If A > H:
    gain_rate = G × (A - H) / (1 - H)
    R_after_accuracy = min(1, R_start × (1 + gain_rate))
Else if A < L:
    loss_rate = D × (L - A) / L
    R_after_accuracy = R_start × (1 - loss_rate)
Else:
    R_after_accuracy = R_start
```

Defaults are `d = 0.10`, `a_gain = 0.90`, `c = 0.95`, `G = 0.05`, and `D = 0.10`.
Exactly at either cutoff there is no change. Both directions are linear outside
the neutral band; no consecutive-round requirement or temporal averaging applies.
With the default gain settings, perfect accuracy receives the maximum gain.
Zero accuracy receives the maximum accuracy loss only when the loss cutoff is
positive. The same `D` also caps the total loss after service penalties.

The implementation uses Q18 integers with U256 products:

```text
L_Q = saturating_sub(B_Q, d_Q)
H_Q = max(a_gain_Q, floor(c_Q × B_Q / Q), L_Q)
gain_rate_Q = floor(G_Q × (A_Q - H_Q) / (Q - H_Q)), if A_Q > H_Q
loss_rate_Q = floor(D_Q × (L_Q - A_Q) / L_Q),       if A_Q < L_Q
delta = floor(R_start_Q × applicable_rate_Q / Q)
```

Only the applicable branch runs. A zero loss cutoff can never enter the loss
branch, and a full-scale gain cutoff can never enter the gain branch, so neither
endpoint divides by zero. Rates and reputation deltas are rounded down separately;
a very small adjustment can therefore be zero.

### Examples and figures

With a perfect peer median, the loss cutoff is **90%** and the gain cutoff is
**95%**. These examples start at 80% reputation and exclude service penalties:

| Raw accuracy | Accuracy adjustment rate | Resulting reputation |
| ---: | ---: | ---: |
| 100% | +5% | 84% |
| 97% | +2% | 81.6% |
| 95% | 0% | 80% |
| 90% | 0% | 80% |
| 72% | −2% | 78.4% |
| 45% | −5% | 76% |
| 0% | −10% | 72% |

The rates are fractions of starting reputation, not percentage points on the
full reputation scale. A peer median of 90% gives an 80% loss cutoff and a 90%
gain cutoff; raw accuracy of 95% then earns a 2.5% gain. Without usable peers,
there is no accuracy loss, but that same gain requirement applies.

For three positive-weight scorers where A scores both peers 0.02, B scores
both peers 0.03, and C scores both peers 0.30, default accuracy and reputation
adjustments are:

| Node | Raw accuracy | Other scorers' median | Loss cutoff | Accuracy adjustment rate |
| --- | ---: | ---: | ---: | ---: |
| A | 84.30% | 77.57% | 67.57% | 0% |
| B | 85.40% | 77.02% | 67.02% | 0% |
| C | 69.74% | 84.85% | 74.85% | approximately −0.683% |

Equal 30% accuracies leave all reputations unchanged. Accuracies of 30%, 29%, and
28% also leave all unchanged. With 30%, 30%, and 10%, only the 10% scorer loses
reputation, at 5% of its starting value. Separate service penalties can still apply.

![Separate accuracy loss and gain cutoffs with a neutral band, including a low peer median.](figures/reputation-rates.svg)

![Illustrative reputation histories with a fixed perfect peer median, starting at 80%. Trajectories stop when removal is scheduled.](figures/reputation-over-rounds.svg)

With a fixed perfect peer median and no service penalties, zero accuracy takes
80% reputation below the default 10% removal minimum after 20 qualifying rounds.
Accuracy of 45% does so after 41 rounds. These are illustrations with constant
evidence, not a prediction for changing peer populations or scoring accuracy.

### Eligibility and configuration

An accuracy adjustment requires an accepted round, a snapshot node with
usable accuracy evidence, an existing reputation entry, and no pending removal.
The node must either have immunity or reputation at or above the snapshotted
removal minimum. A node with no usable accuracy reference
gets neither an accuracy gain nor an accuracy loss. Its service penalties can
still apply when other nodes actually assessed it. Cancelled rounds apply no
reputation adjustments; empty rounds create no non-participation penalty.

All five reputation fields belong to `MatrixReputation`, defined separately in
[the reputation policy module](../../utilities/matrix_reputation.rs). Defaults and
initial inclusive owner ranges are:

| Field | Default | Collective minimum | Collective maximum |
| --- | ---: | ---: | ---: |
| `reputation_gain_min_accuracy` | 90% | 80% | 95% |
| `reputation_gain_peer_factor` | 95% | 90% | 99% |
| `reputation_accuracy_tolerance` | 10 percentage points | 5 points | 20 points |
| `max_reputation_decrease` | 10% | 1% | 10% |
| `max_reputation_increase` | 5% | 0% | 7% |

The exact subnet owner signs `owner_set_matrix_reputation(subnet_id, reputation)`
with all five fields in Q18. Other accounts, validator coldkeys/hotkeys without
subnet ownership, Root, and collective origins cannot use this signed owner call.
The subnet must exist and use Matrix; Registered and Active subnets can be configured.
The call obeys the global network pause and rejects out-of-range values atomically.

`SubnetMatrixReputation(subnet_id)` stores the current requested policy directly.
Validated updates write immediately, with no pending policy or activation cooldown.
Repeated updates replace the current request; every newly opened round snapshots
its effective value. Ownership changes use the canonical current owner for future
submissions. After permanent subnet removal, idle cleanup deletes this configuration.
`MatrixReputationUpdated` reports the full requested policy, owner, and subnet.
The policy never changes an already-open round.

The same immediate-update rule applies to Matrix's snapshotted service reputation
factors, minimum node reputation, minimum-weight reputation threshold, and subnet
delegate reward percentage. Service factors are stored in
`SubnetMatrixServiceReputationFactors`; the scalar settings use their current
storage values. Their owner calls emit `MatrixServiceReputationFactorsUpdated`,
`MatrixMinSubnetNodeReputationUpdated`, `MatrixMinWeightReputationThresholdUpdated`,
and `MatrixDelegateStakeRewardsPercentageUpdated`.
Delegate percentage updates retain the absolute-change bound and block-based
update-rate limit. Attestation policy changes apply to future elections immediately.
Registration queue duration changes still take effect next subnet epoch. Queue duration and queue immunity do not apply to Matrix. Matrix's separate
node-removal immunity is described below.

The collective sets inclusive field-by-field bounds through
`set_matrix_reputation_bounds(MatrixReputationBounds { min, max })`, requiring the
same `SuperMajorityCollectiveOrigin` as algorithm configuration (4/5 in this runtime).
Bounds may be equal to fix a field. Invalid ranges write nothing. Administrative
implementations live in [admin.rs](../../admin/admin.rs); owner updates live in
[owner.rs](../../utilities/owner.rs).

Bounds apply immediately to future round snapshots, including previously requested
current policies and compiled defaults. Each new round clamps requested
values to the then-current bounds, without scanning subnets. Stored requests are
retained: if bounds later widen, a previously clamped request can become effective
again. Read `MatrixRounds(...).reputation` for an open round's authoritative policy;
`matrix_reputation` resolves a requested policy under the current bounds.
An existing round never consults changed bounds during settlement. Bounds changes
emit `MatrixReputationBoundsUpdated` with the complete limits.

Collective bounds must respect the protocol's arithmetic limits: gain minimum is
strictly between zero and Q; gain peer factor is below
Q; tolerance and gain/loss maxima are at most Q. Within
those limits the collective can broaden the initial owner ranges. A tolerance of
Q disables accuracy losses; zero permits losses for any shortfall below peers.
A maximum increase of zero disables accuracy gains. A maximum decrease of zero
prevents net node reputation losses, including service penalties; the initial owner
range excludes that value. Existing shared service-penalty factors and minimum
node reputation keep their separate bounded owner controls.

Gains are capped at Q. Proportional gains cannot increase zero reputation, and
nodes outside immunity that are already below the removal minimum are removed
without recovery. Immune nodes can recover from below the minimum through accuracy gains. Accuracy's
reward-blend allocation does not enable or disable this reputation rule.

## Other reputation changes

### Order matters

Here “positive performance” means strictly greater than zero. A received zero
can trigger the absence penalty; there is no configurable performance threshold.
These checks do not rewrite performance scores or their reward shares.

For an eligible node in a valid round, settlement calculates reputation locally
in this order. No identity or stake participation threshold gates these changes:

| Order | Condition | Adjustment |
| ---: | --- | --- |
| 1 | Node with an independent accuracy reference | Apply the configured accuracy gain or loss |
| 2 | At least one other positive-weight node assessed it, but received performance is zero | Apply `absent_decrease` |
| 3 | An external weighted assessment exists and the node's final emission weight is strictly below the configured minimum weight | Apply `below_min_weight_decrease` |
| 4 | Node after all adjustments | Enforce the total loss cap against starting reputation |
| 5 | Final reputation is below the minimum and the node is not immune | Mark for removal; skip its node reward |

Each of these two shared decrease factors defaults to **10% of reputation at
that step**. The minimum-weight threshold itself defaults to **zero**, disabling
that particular penalty unless the threshold is positive. It tests
`W_i`, the final emission share, not raw performance or accuracy.

For example, a node at 80% reputation with perfect accuracy first reaches 84%.
One 10% service penalty produces 75.6%. Two would produce 68.04% before the cap,
but the total-loss floor is 72%, so the final reputation is **72%**.
The loss budget always uses starting reputation, not the value after a gain:

```text
floor_Q = R_start_Q - floor(R_start_Q × max_reputation_decrease_Q / Q)
R_final_Q = max(R_after_service_penalties_Q, floor_Q)
```

Every Matrix node uses this total-loss cap. It also applies to assessed
workers without accuracy evidence. An accuracy gain is still applied when a
service penalty will follow; its capped value is used before each penalty.

A node that submits no scores but receives positive performance gets no accuracy
increase or non-participation penalty. Its reputation stays unchanged unless its
final reward share triggers a configured minimum-weight penalty. An empty
revealed list is treated the same way. A received zero can still trigger the
absence penalty; omitting one's own row does not excuse poor assessed performance.

Changes use the round's snapshotted factors; later policy changes cannot alter them.
The final change is persisted once and emits `NodeReputationUpdate`. An unchanged
value produces neither that write nor that event.

### Subnet reputation

Subnet reputation is separate from each node's reputation. An accepted Matrix round
increases it through the shared helper when at least the snapshotted
`min_subnet_nodes` targets have positive received performance. The helper's
participation input is the fraction of eligible **nodes** with nonempty reveals,
regardless of validator ownership or voting stake. `NoScores` does not apply the
Attestation proposer-absence reputation/slashing path. Shared subnet lifecycle
checks still apply independently of this consensus mechanism.

## Slashing and removal

### Node removal immunity

Matrix nodes receive **10 eligible subnet epochs** of immunity by default. The
subnet owner can call `owner_set_matrix_node_immunity_epochs(subnet_id, value)`
to choose **1–100 epochs**, inclusive. These limits are runtime constants
`MinMatrixNodeImmunityEpochs` and `MaxMatrixNodeImmunityEpochs`. The current value
is stored in `SubnetMatrixNodeImmunityEpochs` and exposed as
`matrixNodeImmunityEpochs` in subnet RPC information.

Protection starts at the node's first eligible consensus epoch. If a node joins
an active subnet during epoch `e`, it can score from `e + 1`; with the default
it is protected in rounds `e + 1` through `e + 10`. Round `e + 11` is the first
unprotected round. Bootstrap nodes start their window at the subnet's initial
consensus-eligibility epoch, so time spent in subnet registration does not use up
protection. These are ordinary subnet-local epochs, not successful-round counts
or the queue's pause-adjusted clock. Paused epochs advance this clock, although
no automatic Matrix settlement/removal runs during the pause.

Each round freezes the duration in `policy.node_immunity_epochs` and the protected
IDs in `immune_nodes`. Protection covers settlement of the entire round. Owner
updates take effect immediately for future snapshots, including existing nodes;
they cannot rewrite an open round or restore a node already quarantined. The
update emits `MatrixNodeImmunityEpochsUpdated`. Subnet removal deletes the setting.

Immunity blocks automatic quarantine/removal for low reputation and replacement
by a registering node. Registration uses the current round's frozen protection;
nodes outside that roster use its duration with their first eligible epoch. If
no current round exists, registration uses the current owner setting and the
same eligibility-based clock. Scoring, rewards,
and reputation gains/losses continue normally. An immune node below the minimum
can still recover and earn rewards. After protection expires, the normal removal
threshold applies. Voluntary exits, collective removals, and whole-subnet removal
remain available. Immunity does not add a queue or another node classification.

### Does Matrix slash a node's stake?

**No. The current Matrix settlement path does not apply a token slash** for
inaccurate scoring, missed commitments, missed reveals, abstentions, or a round
with no scores. It has no elected proposer and does not invoke the Attestation proposer
slash path. Some slash settings exist in the shared policy structure, but their
presence does not make them active Matrix rules.

| Outcome | What changes | Is this a Matrix stake slash? |
| --- | --- | --- |
| Lower scoring accuracy | Accuracy component of emissions; possibly reputation | No |
| Missed/abstained reveal | No accuracy component; assessed workers can still earn performance rewards; no automatic reputation penalty | No |
| No nonempty revealed lists | Recorded allocation retained; behavioral reputation unchanged | No |
| Reputation below minimum, outside immunity | Quarantine/removal from subnet participation | No |
| A hypothetical rule deducting already-staked tokens | Would reduce a stake balance | Such a Matrix rule is not implemented |

Registration burns, transaction/gas charges, and the chain's block-validator
slashing rules are separate mechanisms. A network validator identity is not the
same role as a BABE/GRANDPA block-producing validator. See the
[validator guide](../../../../../docs/validators.md) for the latter.

### What removal does

The default minimum node reputation is **10%**. Removal uses the round's
snapshotted minimum and a strict comparison: `R < minimum`.
Exactly the minimum is not below it. Immune nodes are exempt from automatic removal.

```mermaid
flowchart TD
    R[Compute final reputation for the node] --> M{Below snapshotted minimum?}
    M -->|No| E[Continue normal eligibility and reward processing]
    M -->|Yes| I{Immune in this round?}
    I -->|Yes| E
    I -->|No| P[Stage pending admitted-node removal]
    P --> Q[Quarantine: no node reward or new consensus submissions]
    Q --> C[Shared bounded cleanup removes admitted membership]
    C --> S[Preserve stake and canonical ownership records]
    S --> W[Coldkey may use the normal withdrawal and unbonding path]
```

Staging removal makes the node ineligible for its settlement reward immediately;
physical cleanup may finish later. A pending node cannot commit or reveal Matrix
scores and is excluded when new rounds open. Already accepted rows stay in their
original round; removal does not rewrite everyone else's averages or redistribute
the removed node's emission share.

The shared removal helper preserves `NodeSubnetStake` and `SubnetNodeValidatorId`
so the canonical coldkey retains access to stake after membership is removed.
Withdrawal and unbonding remain explicit staking operations; removal is neither
a slash nor an automatic transfer to a wallet. See [staking and exits](../../../../../AGENTS.md#remove-stake-and-claim)
and the [node-staking implementation](../../stake/node_staking.rs).

In a valid round, including `NoScores`, a node already below the minimum and
outside immunity can be staged for removal without another accuracy adjustment. This checks its existing
reputation. Cancelled rounds do not stage removals.

## Pauses, invalid rounds, and cleanup

Global pause blocks the public Matrix calls through the common pause guard.
Global resume invalidates unfinished rounds opened at or before the resume block.
Their commits/reveals are rejected, and a subsequently processed cancelled round
retains its recorded allocation without rewards or reputation updates.

At a subnet slot, settlement processes only the immediately preceding local epoch.
Older skipped rounds are not replayed; their skipped allocations are not invented.
A missing round is simply not settled.

Before calculation, settlement validates the stored roster order and bounds
(3 through 128), eligible node ownership, stake total, parameters, and the shape
of all stored partial rows. Scores may use the full u128 range. Unusable evidence
produces `Cancelled` with no node metrics. Valid evidence with no nonempty rows produces `NoScores`,
with zero node metrics and no behavioral reputation changes. Both outcomes use the shared
allocation-retention path, but only `Cancelled` freezes all reputation changes.

History cleanup runs incrementally through the shared `on_idle` scheduler. Live
subnets retain at least 128 completed local epochs plus the current round; deletion
is best effort when idle block weight is available, so history can accumulate beyond
that window. Removal preserves the global configuration and schedules historical records
for bounded cleanup. Financial retries keep priority over history cleanup.

## Operating and inspecting a Matrix subnet

### Worker sequence

Nodes that only perform work do not need to commit or reveal scores. They must
still expose their work to the subnet's off-chain assessment protocol. The
following sequence applies to nodes that choose to submit assessments.

1. Read the subnet's mechanism and the exact `MatrixRounds(subnet_id, epoch)` record.
   Verify that your node is an eligible submitter and determine its effective hotkey.
2. Run the subnet's off-chain work/scoring protocol. Build an ordered subset of the stored
   roster with unsigned u128 scores. Include explicit zeros only for targets assessed as zero.
3. Save the raw row and a fresh secret salt. Calculate the commitment with the
   canonical SCALE layout and submit during the commit phase.
4. Confirm commitment inclusion. Reveal the saved bytes during the reveal phase;
   confirm that the reveal succeeded before discarding the salt.
5. After settlement, inspect the outcome, weights, reputation events, and reward
   results. A successful reveal is not a promise of a positive reward.
6. On timeout, reconcile stored state and events before retrying. Do not assume an
   unobserved transaction failed; duplicate successful commitments/reveals are rejected.

The pallet does not execute the subnet's workload or prove that a score describes
real-world performance. Peer discovery, task validation, scoring methodology,
secure key handling, and timely submission remain responsibilities of the subnet
application. Do not disclose salts before the reveal phase.

### Storage to inspect

| Storage | Key | What it tells you |
| --- | --- | --- |
| `SubnetsData` | Subnet ID | Mechanism and lifecycle state |
| `MatrixConfig` | No key; network-wide | Collective accuracy and commit-timing parameters; writes apply immediately for future snapshots |
| `MatrixVotingLimits` | No key; network-wide | Collective inclusive minimum/maximum for both voting fields |
| `SubnetMatrixVotingParameters` | Subnet ID | Current requested owner voting parameters; each round freezes bounded values in `voting` |
| `MinSubnetNodes` | No key; network-wide | Universal minimum admitted population, default 3 |
| `MaxAttestationSubnetNodes` | No key; network-wide | Attestation admission cap, default 256 |
| `MaxMatrixSubnetNodes` | No key; network-wide | Matrix admission cap, default 128 |
| `MatrixReputationLimits` | No key; network-wide | Collective minimum/maximum for each reputation field |
| `SubnetMatrixReputation` | Subnet ID | Current requested owner reputation policy |
| `SubnetMatrixNodeImmunityEpochs` | Subnet ID | Owner-configured automatic-removal immunity, default 10; runtime bounds 1–100 |
| `SubnetMatrixServiceReputationFactors` | Subnet ID | Current service reputation factors |
| `MatrixRounds` | Subnet ID, local epoch | Frozen roster and `roster_hash`, weights, protected `immune_nodes`, Matrix policy, algorithm `parameters`, bounded `reputation`, and block boundaries |
| `MatrixCommitments` | Subnet ID, local epoch, node ID | Commitment hash |
| `MatrixRows` | Subnet ID, local epoch, node ID | Exact revealed partial list of u128 scores |
| `MatrixResults` | Subnet ID, local epoch | Outcome, revealed weight, nonempty-row node count, and per-node metrics |
| `SubnetNodeReputation` | Subnet ID, node ID | Current reputation, which may differ from a past round's value |
| `PendingAdmittedNodeRemovals` | Subnet ID | Nodes already quarantined pending physical removal |
| `SubnetRewardCapacitor` | Subnet ID | Retained allocation available for future eligible supplements |
| `ConsensusRoundSettlementStatus` | Subnet ID, local epoch | Whether a round's outcome has been finalized |

Each node result contains `performance`, `has_received_assessment`, `accuracy`,
`has_accuracy_reference`, and `weight`. The assessment flag distinguishes an explicit
zero score from missing external evidence. `revealed_nodes` counts eligible nodes that supplied nonempty rows,
including nodes with zero voting weight. `revealed_weight` sums their frozen node
weights. Neither is an acceptance threshold. The ownership map's length counts
eligible nodes, not distinct validator IDs.

Subnet RPC information reports `consensusMechanism: "matrix"`. Existing Attestation
round queries remain specific to Attestation; Matrix reports no actionable
Attestation proposal/attestation window. Use metadata-backed Matrix storage queries
for Matrix rounds. No synthetic proposer is stored.

### Events

| Event | Meaning |
| --- | --- |
| `MatrixRoundOpened` | New round snapshot stored |
| `MatrixScoresCommitted` | A node's commitment accepted |
| `MatrixScoresRevealed` | A reveal accepted, including whether it abstained |
| `MatrixRoundSettled` | Final outcome: `Accepted`, `NoScores`, or `Cancelled` |
| `ConsensusRoundCancelled` | Shared cancellation/allocation-retention path processed |
| `NodeReputationUpdate` / `SubnetReputationUpdate` | Stored reputation changed; unchanged values emit no event |
| `SubnetNodePromoted` / `SubnetNodeRemoved` | Membership progression or completed removal |
| `SubnetRewards` | Shared reward reporting for settlement |

### Common submission failures

| Error | Typical cause |
| --- | --- |
| `InvalidConsensusMechanism` | The subnet is not configured for the called mechanism |
| `MatrixRoundNotFound` | The requested round has not opened or is no longer retained |
| `MatrixRoundClosed` | The round has already settled |
| `ConsensusRoundCancelled` | The round was invalidated by global resume |
| `InvalidValidatorId` | The authenticated node/validator identity is not an eligible submitter in this snapshot |
| `MatrixNodeQuarantined` | The node is pending removal |
| `NotCommitPeriod` / `NotRevealPeriod` | The current block is outside the snapshotted commit or reveal phase |
| `AlreadyCommitted` / `AlreadyRevealed` | That node already completed the relevant action |
| `NoCommitFound` | Reveal was attempted without a stored commitment |
| `InvalidMatrixScores` | Self/unknown/duplicate target or invalid ordering |
| `RevealMismatch` | Scores, salt, or commitment inputs do not match |

Wrong-hotkey calls also fail the shared ownership checks. These submission errors
are not immediate reputation or stake penalties. A node that never reveals has
no accuracy component but may still receive performance rewards from peer assessments.

## Properties and limitations

| Feature | What it achieves | What it does not establish |
| --- | --- | --- |
| Frozen voting and policy snapshots | Prevents mid-round stake/configuration changes from rewriting the calculation | Does not freeze future rounds |
| Commit/reveal | Prevents choosing a new commitment after current-round reveals begin | Does not prevent prior-round copying or coordination before commits |
| Raw u128 scores and per-target averages | Keeps partial and full lists comparable; omissions do not dilute assessments | Requires a common off-chain measurement scale |
| Accuracy over overlapping targets | Supports independent sectors without a coverage requirement | Does not reward scoring volume; selecting easy targets can yield high accuracy |
| No self-score | Removes a direct self-vote | Does not exclude all same-validator siblings from received performance |
| Accuracy reference from other nodes | Excludes the scorer's own row from its accuracy benchmark | Does not prevent collusion, including among nodes sharing a validator |
| No participation quorum | Scores remain usable at any turnout and with any validator ownership distribution | A small participating stake fraction can determine the round's result |
| Evidence-based reputation | Applies accuracy rules when a reference exists; optional scoring enables dedicated workers | Sparse peer evidence is not proof of truthful scores |
| Peer-relative reputation rule | Tolerates a gap below peers, requires high accuracy for gains, and caps total loss | Equally poor scoring can persist; agreement is not independent proof of off-chain correctness |
| Exact-once settlement and retained failed credits | Prevents replaying outcomes and retains failed payment operations | Does not make every credit immediately successful |

The accuracy reference is stake-weighted peer agreement. An honest minority can
therefore disagree with the majority and receive an accuracy penalty. Thresholds,
maximum rates, and the subnet's off-chain scoring protocol should be considered
together. The emissions blend and reputation thresholds answer different policy
questions and can be configured independently.

For `N` targets and `M` submitters, there are at most `M × (N - 1)` submitted scores.
The implementation caches weighted column totals and subtracts the scorer's own
contribution to avoid rescanning every row for every scorer/target reference. Work and retained
score data still grow approximately quadratically when all nodes submit.

## Source map and reproducing the graphs

| Topic | Source |
| --- | --- |
| Algorithm types, score encoding, validation, result fields | [types.rs](types.rs) |
| Reputation types, defaults, bounds, and policy resolution | [matrix_reputation.rs](../../utilities/matrix_reputation.rs) |
| Collective node-limit, algorithm, and reputation-bounds updates | [admin.rs](../../admin/admin.rs) |
| Owner reputation scheduling | [owner.rs](../../utilities/owner.rs) |
| Snapshots, commitments, submission guards | [mod.rs](mod.rs) |
| Normalization, performance, independent accuracy, emission weights, reputation rates | [math.rs](math.rs) |
| Settlement, reputation ordering, reward eligibility | [settlement.rs](settlement.rs) |
| Matrix-only settlement/opening resource reservations | [slot.rs](slot.rs) |
| Mechanism dispatch and shared optional maintenance | [utilities/slot.rs](../../utilities/slot.rs) |
| Incremental Matrix history deletion | [history.rs](history.rs) |
| Matrix policy snapshot and reader | [types.rs](types.rs), [policy.rs](policy.rs) |
| Attestation policy snapshot and reader | [Attestation policy](../attestation/policy.rs) |
| Shared voting-weight snapshot | [voting.rs](../voting.rs) |
| Shared reward credits | [rewards.rs](../../bank/rewards.rs) |
| Shared reputation helpers | [reputation.rs](../../utilities/reputation.rs) |
| Removal and preserved stake ownership | [subnet_node.rs](../../utilities/subnet_node.rs) |
| Runtime defaults and epoch configuration | [common.rs](../../../../../runtime/src/configs/common.rs) |
| Behavioral examples and regression coverage | [Matrix tests](../../tests/matrix.rs) |

The four SVG graphs are committed alongside this guide, so reading the README
requires no plotting tools or network service. Mermaid diagrams render in Markdown
viewers that support Mermaid; nearby prose and tables explain the same behavior.

[figures/generate.py](figures/generate.py) uses Matplotlib to regenerate the plots.
It evaluates the reputation examples with Q18 integer arithmetic, checks known
points on both curves, verifies the worked example against exact fractions, and
stops simulated trajectories when reputation falls below the configured minimum.
[figures/examples.json](figures/examples.json) contains the underlying example data.
This is documentation tooling, not runtime code or a benchmark implementation.

From the repository root, with Matplotlib installed in a Python environment:

```sh
python3 pallets/network/src/consensus/matrix/figures/generate.py
```

To additionally generate PNG previews for visual inspection:

```sh
python3 pallets/network/src/consensus/matrix/figures/generate.py --preview-dir /tmp/matrix-readme-figures
```

## Subnet-slot resource accounting

At an assigned subnet slot, `on_initialize` reads the subnet's consensus mechanism
and dispatches to exactly one handler. Matrix reserves its settlement and next
round opening together in [slot.rs](slot.rs). Attestation reserves its own settlement
and proposer election in [its slot module](../attestation/slot.rs). Neither mechanism
adds the other's consensus resource weights. Both reservations are checked separately
against the runtime's `MaximumHooksWeight` during integrity testing.

Matrix's reservation remains conservative and provisional: 400 ms of execution
allowance for settlement and 50 ms for opening, plus independent database and
proof allowances at the runtime Matrix node ceiling. These are resource weights,
distinct from stake voting weights or reward shares. The shared voting-weight
snapshot helper does not combine Attestation and Matrix consensus rounds.

After mandatory consensus work, the common dispatcher meters pending admitted-node
cleanup and burn maintenance against the remaining budget. Matrix skips node queue
admission and queued-node cleanup. Its fixed-size burn update reserves a conservative
1 ms and 64 KiB plus database weight separately from mandatory consensus work.
The hook then considers stake swaps. A direct request to open a Matrix round
reserves only opening, without also charging settlement. Insufficient reference
time or proof budget prevents mandatory slot execution before either settlement
or opening changes state.

The [2026-12-03 slot-separation report](../../../benchmark-results/matrix-slot-separation-2026-12-03/README.md)
records the returned hook charge, runtime budget percentages, fresh compiled-Wasm
measurements and regression results for this accounting.

The default admission cap and runtime ceiling are now **128 nodes**. The
[2026-12-06 production-ceiling benchmark](../../../benchmark-results/matrix-block-weight-2026-12-06/README.md)
measures the current queue-free, all-Active implementation. A complete settlement
and next-round hook charges **29.35% of full-block reference time and 20.21% of
full-block proof** (587.093 ms and 6,780,791 bytes), with empty optional removal
and swap work. Across 320 compiled-Wasm timing samples, the largest tested
execution plus database cost is **6.08%** of full-block reference time, and the
estimated proof allowance is **2.62%**. Installed conservative reservations are
unchanged by that benchmark. Commit/reveal transactions are separate; the report
includes their signed weights and whole-round accounting.

The
[2026-12-05 active/full-queue campaign](../../../benchmark-results/matrix-active-queue-2026-12-05/README.md)
validated this ceiling before adoption, when Matrix still used the registration queue.
At that revision, with 128 Active nodes the hook charged
29.39% of full-block reference time and 21.02% of full-block proof allowance.
With the then-maximum 64 queued nodes it charged 30.49% and 25.48%, respectively.
These are separate resource limits, not percentages to add together. Matrix's
reservation formulas remain provisional; this cap update does not recalibrate them.

Commit and reveal submissions now use independently generated weights from the
[removal-lookup calibration](../../../benchmark-results/matrix-removal-lookups-2026-12-06/README.md).
Each reserves the maximum of its successful and rejected paths in time and proof,
with a measured timing margin and explicit database charges. These weights cover
the 128-node ceiling and are separate from Attestation, Matrix administration,
and settlement reservations. The older fixed submission charges and resulting
capacity limits below are historical. The split reduces Matrix's encoded policy
from 428 to 136 bytes. Each mechanism's slot constructs its own policy after
settling the preceding round; shared reward arithmetic reads only the two reward
percentages from that mechanism's snapshot.
Each Matrix round also stores its 32-byte roster hash once at opening; reveal
verification reuses it. Submission proof allowances include this field. The
commitment encoding remains unchanged, and hook reservations remain provisional.

<a id="capacity-measurements"></a>

## Capacity measurements — 2026-11-25

These measurements predate the 2026-11-26 accuracy-based reputation update and
the subsequent switch to node-based participation without quorum. They are
historical evidence, not a calibration of the current settlement implementation.
References to failed quorum below describe that measured revision only. Current
benchmarks use sparse-stake and no-scores cases instead. At the time of this historical campaign, the configured Matrix
cap was 64 nodes. The current cap is 128.

**512 is the largest tested Matrix population that fits the measured per-subnet
budget.** Its settlement and next snapshot use 892.9 ms of reference-time
weight: 44.6% of a full block and 89.3% of the Network hook allowance.
The current network hard bound is 512. This study does not establish a ceiling
above that bound. **The configured Matrix limit at that revision was 64.**

The tables use benchmark-derived costs. The current runtime's provisional charges
are recorded below; raising the cap also requires replacing those charges and
verifying complete production blocks at the selected bound.

### Block budgets and units

`Weight::from_parts(ref_time, proof_size)` has two independent limits. Reference
time is expressed in picoseconds: **1 ms = 1,000,000,000 ref_time units**.
The millisecond figures below include production RocksDB weights; they are weight
equivalents, separate from the chain's six-second target block interval.

| Budget | Reference time | Proof size |
| --- | ---: | ---: |
| Entire block | 2,000 ms | 32 MiB |
| Network `on_initialize` hook | 1,000 ms | 16 MiB |
| Normal transactions, before accounting for other block work | 1,500 ms | 24 MiB |

Normal transactions also have a **3.75 MiB encoded-length limit**. All dimensions
must fit. Normal transactions cannot use their entire class allowance when that
would exceed the block's total after hooks. Runtime limits and signed-transaction
charges are read by `runtime/src/tests/matrix_capacity.rs`.

### Matrix settlement and next snapshot

This work executes once per subnet's 20-block epoch, at its assigned slot. Costs
cover the slowest sampled healthy settlement, failed-credit settlement, probation
promotion or failed-quorum case, plus the next frozen stake snapshot. They include
RocksDB charges and a fixed selector allowance of 1 ms / 32 KiB.

| Nodes | Weight (ms) | Full-block execution | Hook execution | Proof (MiB) | Full-block proof |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 81.3 | 4.1% | 8.1% | 0.50 | 1.6% |
| 128 | 143.1 | 7.2% | 14.3% | 0.92 | 2.9% |
| 224 | 249.8 | 12.5% | 25.0% | 1.83 | 5.7% |
| 256 | 284.7 | 14.2% | 28.5% | 2.21 | 6.9% |
| 320 | 440.6 | 22.0% | 44.1% | 3.10 | 9.7% |
| 352 | 536.9 | 26.8% | 53.7% | 3.60 | 11.3% |
| 384 | 509.8 | 25.5% | 51.0% | 4.14 | 12.9% |
| 448 | 640.0 | 32.0% | 64.0% | 5.34 | 16.7% |
| 512 | 892.9 | 44.6% | 89.3% | 6.69 | 20.9% |

These are measured maxima from separate runs, so execution times need not form a
smooth curve. Estimated proof bounds come from FRAME's maximum PoV analysis.
The probes execute settlement and opening directly, independently of the
provisional admission weights. Optional maintenance and history cleanup need
separate calibrated allowances when adopting a higher bound.

### Score submissions and one subnet's peak block

Every active node submits one signed commit and one signed reveal per epoch. A
reveal contains `N - 1` scores. The model spreads each phase over its ten blocks,
using at most `ceil(N / 10)` calls per subnet per phase block. The settlement
block starts that subnet's next commit phase, so its peak includes settlement,
next snapshot, that block's commits and the runtime's 0.431614 ms block base.

Call figures include the maximum sampled normal/larger-state call cost, RocksDB,
and the runtime's signed-extension/base-extrinsic overhead. Proof accounting also
includes encoded transaction length. Larger-state cases fill subnet metadata and
quarantine sets. Applying the largest per-call profile to every row gives a
conservative projection, rather than one simultaneous state of all subnets.

| Nodes | Signed commit (ms) | Signed reveal (ms) | Calls/phase block | One-subnet peak (ms) | Full-block execution | Full-block proof |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 1.781 | 1.709 | 7 | 94.2 | 4.7% | 2.1% |
| 128 | 1.687 | 1.850 | 13 | 165.5 | 8.3% | 3.9% |
| 224 | 1.687 | 2.119 | 23 | 289.0 | 14.5% | 7.9% |
| 256 | 1.766 | 2.468 | 26 | 331.1 | 16.6% | 9.5% |
| 320 | 1.861 | 2.140 | 32 | 500.6 | 25.0% | 13.1% |
| 352 | 1.991 | 2.327 | 36 | 609.0 | 30.4% | 15.3% |
| 384 | 2.023 | 2.365 | 39 | 589.1 | 29.5% | 17.5% |
| 448 | 2.070 | 2.845 | 45 | 733.6 | 36.7% | 22.3% |
| 512 | 2.104 | 3.207 | 52 | 1002.7 | 50.1% | 27.9% |

This is the Matrix contribution plus block base. Other pallet hooks, global
Network work, optional maintenance, other transactions and idle cleanup consume
additional weight. The peak figures are projections from measured components,
not end-to-end signed block benchmarks at every larger population.

### All 16 subnets using Matrix

Only one subnet settles in an assigned block; submissions from all subnets overlap.
Six to ten subnets are in each phase at a time. Two budgets answer different
capacity questions:

- **Matrix-only:** the measured settlement/snapshot cost plus all 16 subnets'
  submission traffic and block base. This checks the full block and normal-class
  limits, and leaves other work to the remaining budget.
- **Full Network reservation:** reserve the entire 1,000 ms / 16 MiB Network hook
  allowance every block, plus block base, then admit submissions. Other pallet
  work still competes for the remainder.

| Nodes/subnet | Matrix-only block execution | Matrix-only block proof | Matrix-only and normal limits fit? | Full Network reservation fits? |
| ---: | ---: | ---: | :---: | :---: |
| 64 | 13.9% | 9.8% | Yes | Yes |
| 128 | 25.8% | 20.8% | Yes | Yes |
| 224 | 48.5% | 44.3% | Yes | Yes |
| 256 | 60.1% | 53.1% | Yes | Yes |
| 320 | 74.2% | 72.9% | Yes | No |
| 352 | 90.2% | 85.5% | Yes | No |
| 384 | 95.3% | 96.9% | No | No |
| 448 | 124.0% | 121.5% | No | No |
| 512 | 160.9% | 151.4% | No | No |

Among the tested sizes, **352 nodes** fit the Matrix-only projection,
with very little normal-transaction proof headroom. **256 nodes** fit while
reserving the full Network allowance. **224 nodes** retain at least 20%
of that remaining submission allowance; this was the earlier conservative
recommendation. These are different workload policies, not different per-subnet
algorithmic limits. No integer-by-integer search between the sampled sizes was
performed. A different schedule or mix of subnet mechanisms changes this model.

### What the runtime charged at that revision

The then-64-node runtime used its provisional fixed weights. Each signed commit
or reveal currently books **29.745787 ms**, about
1.49% of the full execution budget per transaction. The recorded
64-node hook fixture (failed quorum, next snapshot and empty queue maintenance)
charges **572.218 ms / 4.44 MiB**, or
28.6% / 13.9% of a full block. Other optional work can increase the hook charge.
These fixed reservations explain why measured capacity and present admission
capacity differ.

The signed Executive check retains actual initialization and timestamp charges,
reserves the full Network allowance, and successfully applies **33 commits** or
**33 reveals**. The next transaction is rejected with `ExhaustsResources`, and
its state changes are rolled back as a block builder would do. Successful calls
persist their rows/commitments and advance the signer nonce. This validates
current accounting; it does not install benchmark-derived production weights.

### Evidence and reproduction

The combined dataset has **1,700 timed executions and 170 storage
measurements** across nine populations. The original dataset contributes 920 / 92;
the follow-up adds larger-state calls at 64, 128, 384 and 512, all nine scenarios
at 320, 352 and 448, and a second settlement-path run at 512. Each run uses two
equivalent component values (`n / 2`) with ten repeats each. Confirmation runs
retain the largest measured costs. No global linear model is fitted to quadratic
work.

Measurements used optimized compiled Wasm on an Intel i7-11800H under WSL2, with
the pinned SDK's benchmark CLI, proof recording and verification. Protocol and
benchmark source hashes were checked before reusing the research Wasm. Timing
runs did not overlap compilation or tests. The fixtures reuse funded pools and
real reward destinations, bounded allocation maps, dense full-width scores,
failed-credit handling and promotion verification. Both runtime Matrix capacity
checks pass, including real signed admission and hook settlement/opening.

See [block weights in CSV](../../../benchmark-results/matrix-block-weight-2026-11-25/block-weights.csv),
[the complete analysis](../../../benchmark-results/matrix-block-weight-2026-11-25/capacity.json),
[follow-up raw results](../../../benchmark-results/matrix-block-weight-2026-11-25/),
and [the original raw results](../../../benchmark-results/matrix-2026-11-25/).
Raw `ref_time` values, proof bytes, per-call costs, peaks, averages, source/runtime
hashes, commands and validation logs are retained. Production bounds, generated
weights and consensus code remain unchanged by this benchmark follow-up.

For an independent full sweep, use a node built with `runtime-benchmarks` against
the repository's pinned SDK. The runner creates an isolated checkout and lifts
only the runtime Matrix encoding/weight ceiling to 512 there (fixtures set the
Matrix admission storage to the tested population):

```sh
python3 .maintain/benchmark-matrix-capacity.py /tmp/new-matrix-capacity --node /path/to/hypertensor-node --prepare
python3 .maintain/benchmark-matrix-capacity.py /tmp/new-matrix-capacity --node /path/to/hypertensor-node --sizes 64,128,224,256,320,352,384,448,512 --repeat 10
SKIP_WASM_BUILD=1 cargo test --locked -p hypertensor-runtime --lib tests::matrix_capacity -- --nocapture > /tmp/new-matrix-capacity/signed-overhead.log
python3 .maintain/analyze-matrix-capacity.py /tmp/new-matrix-capacity
python3 .maintain/benchmark-matrix-capacity.py /tmp/new-matrix-capacity --node /path/to/hypertensor-node --restore
```

The saved combined analysis describes the measured revision. Reproducing it from
raw samples requires that revision's analyzer, which expected the failed-quorum
scenario. The current analyzer expects the current sparse-stake and no-scores
scenarios; do not mix measurements from the two algorithms.

Partial generated weights are research artifacts. After a `--prepare` build,
always finish with `--restore`, including after a failed experiment, to restore
the ordinary shared runtime artifact. This follow-up reused the saved research
Wasm and verified that the ordinary 64-node artifact remained unchanged.

# Consensus

Consensus is the per-subnet process that turns an elected validator node's view of subnet performance into on-chain rewards, reputation changes, queue decisions, and penalties.

Consensus is not global block production. It is a subnet-level incentives and attestation system.
Each consensus-live active subnet attempts an election on its own epoch schedule. When its
effective candidate set contains an attributable node, one subnet node is elected to
propose consensus data and the eligible Active-class subnet nodes can attest to that proposal.

Each subnet stores a `ConsensusMechanism` selector for future mechanism-specific routing. The only
supported variant is currently `Attestation`, it is assigned automatically during registration,
and subnet owners cannot change it.

At a high level, consensus answers four questions for each subnet epoch:

- Which subnet nodes performed well enough to receive emissions?
- Did enough Active-class nodes agree with the proposed scoring data?
- Should queued nodes be prioritized or removed?
- Should the proposer, attestors, subnet, or subnet nodes be rewarded or penalized?

## Participants

### Subnet Nodes

Subnet nodes are the entities being scored and rewarded. A subnet node can move through several classifications:

- `Queued`: the node awaits queue maturity and available subnet capacity; it cannot be scored, vote, or earn node rewards.
- `Probation`: the node occupies subnet capacity and can be scored, but cannot propose, attest, or earn node-related rewards.
- `Active`: the node can be scored, elected to propose, attest, and earn node-related rewards.

Only Active nodes are election candidates and attestors. Probation and Active nodes can be scored. The admitted population consists of both classifications; Queued nodes occupy the separate registration queue.

### Validators

A validator is the operator identity behind one or more subnet nodes. The validator identity owns the nodes, controls their coldkey and hotkey settings, and may receive delegated stake from users.

The validator identity itself is not elected. A specific subnet node owned by that validator is elected.

### Subnet Owners

Subnet owners configure subnet-level policy inside network bounds. For consensus, the most important owner controls are validator node-count decay, per-node validator stake-weight power, reputation factors, probation requirements, and queue settings. The admin collective separately controls the network-wide validator-identity attestation percentage.

### Delegators

Delegators can stake to validators. Validator delegate stake is the stake source used for stake-weighted attestation. Direct node stake is still important economic collateral and can be slashed, but the stake-weighted quorum is based on validator delegate stake allocated across the validator's subnet nodes.

## Epoch Flow

Each subnet has an assigned slot inside the chain epoch. When the chain reaches that subnet's slot, the pallet processes that subnet's consensus step.

The hook first reserves settlement, recovery, and election together. The runtime integrity
check uses the same weight calculation at the supported maximum sizes. Election is reserved
against the admitted population because settlement can promote Probation nodes before the
new election. Once admitted, this mandatory work has no second weight gate between settlement
and election.

The normal flow at a subnet's slot is:

1. The immediately preceding subnet epoch is prechecked. Settlement in subnet epoch `S` uses
   `FinalSubnetEmissionWeights[S]` for round `S - 1`; the lookup never uses the current global
   epoch. A missing allocation is zero; a missing proposal receives the normal absence outcome.
2. For a present proposal, attestation ratios are calculated from its stored snapshots.
3. Valid rounds receive their rewards or penalties. Unusable historical election, voting, or
   proposal evidence cancels the round without inventing a consensus decision or penalty.
4. If the subnet is active and consensus-live, it elects an attributable Active-class node for
   the new subnet epoch. Quarantined nodes and nodes missing their validator identity mapping
   are excluded without blocking the remaining candidates.
5. Remaining block weight funds pending node cleanup and consensus-history pruning. Pruning
   visits at most four epochs per slot, including empty epochs, and reserves both database work
   and proof space before deleting a round.
6. If the subnet is active and block weight permits, its registration queue and burn-rate state
   are updated. Queue admission preserves enough weight for the final queue write on every
   iteration, so deferred work cannot invalidate the completed election.

An elected node for the new subnet epoch is then responsible for submitting that epoch's consensus
proposal.

A successful step 4 stores the epoch-keyed elected node, candidate set, and round policy snapshots.
Outcome-dependent subnet and node reputation updates occur when that round reaches settlement;
a missing proposal follows step 1, while a submitted proposal follows steps 2 and 3. Settlement
in epoch `E` evaluates only epoch `E - 1`. Skipped older rounds are not retried, do not block
elections, and expire with the bounded consensus history.

Cancellation preserves the processed round's bounded allocation in the reward capacitor and
emits `ConsensusRoundCancelled` exactly once. Per-round settlement status prevents duplicate
rewards and penalties; it never gates a new election or subnet removal. A repeated call in the
same slot does not settle a freshly elected round. The hook reserves weight for settlement,
recovery, and election before optional maintenance.

Voting-weight totals use wide intermediate arithmetic. If a raw total exceeds `u128`, the linear
weights are proportionally scaled to fit, rounding down and storing their exact resulting sum.
Representable raw weights remain unchanged. Missing balance-time history restarts with zero past
credit instead of preventing reward settlement. Global pause, subnet lifecycle eligibility, and
absence of eligible candidates remain intentional reasons not to elect.

Consensus eligibility and reward eligibility are separate. An active, live subnet attempts an
election at its slot even when it has no emission allocation; a valid effective candidate set can
therefore produce an election independently of allocation. Emission weights for general epoch `G`
only include subnets with an elected validator for subnet epoch `G - 1`, the exact epoch being
settled. This lets a newly activated subnet complete its first consensus round before it can affect
reward normalization.

General-epoch preliminary processing runs at slot zero, before subnet slots. Ordinary reputation,
minimum-node, and stake checks skip an active subnet whose phase-aware local epoch has not reached
`consensus_eligible_from_subnet_epoch`. These checks begin after the subnet reaches its first live slot.

The minimum subnet delegation needed for activation and continued survival is
`MinSubnetDelegateStakeBalance`. This is one governance-configured balance shared by all subnets,
initially 100 tokens under the launch economics. The collective can update it through
`set_min_subnet_delegate_stake_balance`. Other subnets' balances, their counts and states, and
validator delegate stake do not affect this requirement. Equality satisfies the requirement;
only a balance below it is underfunded. The subnet RPC field `currentMinDelegateStake` reports
this configured balance.

Activation checks the base balance under the existing registration/enactment rules. Periodic
survival checks read the base once on `DelegateStakeSubnetRemovalInterval` epochs and apply it
only to Active subnets whose phase-aware local epoch has reached
`consensus_eligible_from_subnet_epoch`. Registered and preparation-period subnets retain
their existing exemptions. Deposits and withdrawals keep their existing rules.

### Overwatch Epochs

Overwatch scoring runs on a slower, global schedule so Overwatch nodes do not have to perform and
submit their off-chain work during every general blockchain epoch. An Overwatch epoch has its own
monotonic ID and anchored start block. Its length and commit cutoff are fixed for the active round
by `ActiveOverwatchEpochLengthMultiplier` and `ActiveOverwatchCommitCutoffPercent`. The active
length is the active multiplier times the general epoch length.

A registered validator identity may register an Overwatch node only after a 2/3 collective vote
places it on the whitelist. Registration also enforces a live Overwatch epoch, the member cap, the
minimum stake, and one active Overwatch node per validator. A 2/3 attempt to clear the whitelist
while its node remains active fails atomically; the validator owner or a 4/5 collective vote can
instead structurally remove the node, which also clears the whitelist and requires a fresh vote
before re-registration.

Collective updates write `OverwatchEpochLengthMultiplier` and
`OverwatchCommitCutoffPercent` as configuration for the next Overwatch epoch. They do not extend,
shorten, or change the phase of the active round. At normal rollover, the pallet snapshots the
latest configured values into the active fields and advances the epoch ID and anchored start block.

When an Overwatch epoch closes, the pallet queues a compact settlement header and a separate
epoch-keyed snapshot. The snapshot freezes the stake-weight exponent, exact interval reward
budget, and each active revealing node's raw stake. Only nodes with the canonical active
validator-to-Overwatch-node relation at close are included, and an epoch with no revealers stores
an explicit empty snapshot. The snapshot is assembled completely before rollover changes any epoch
state; if bounded construction fails, the old epoch remains active and unchanged.

Rollover is aligned with general epoch slot zero and settlement runs in reserved slot one, normally
the following block. If global transaction pause skips a boundary, the active Overwatch clock is
frozen by shifting its anchored start block by the pause duration. Nodes therefore retain the same
commit or reveal time that remained when pause began. Any shifted end is then rounded forward to
the next slot-zero boundary, keeping Overwatch work away from subnet slots.

A delayed settlement uses its matching close-time snapshot and reveal rows: it never falls back to
live stake or a live exponent. A missing snapshot leaves the pending header queued. Removing an
Overwatch node purges its active-round commits and reveals and, if an epoch is pending, removes its
pending reveal row and snapshot entry before scoring. The node is therefore treated as if it never
participated in either unsettled round and cannot receive a pending reward. If removal empties the
pending snapshot, the epoch finalizes explicitly empty. Successful finalization consumes the
header and snapshot exactly once. `LastFinalizedOverwatchEpoch` distinguishes a processed empty
epoch from one that has not been processed.

`OverwatchEpochEmissions` is the budget for one general blockchain epoch. A completed Overwatch
epoch spanning `M` general epochs therefore snapshots the exact saturating product
`M * OverwatchEpochEmissions` at close and distributes no more than that captured budget.
Finalization preserves immutable epoch-keyed subnet weights and node scores for history, while also
publishing a separate latest effective signal and its reproducible close-time inputs. Future
general emission allocations consume only that effective signal. Removing a node recomputes it
from the retained raw inputs without the node; already-written `FinalSubnetEmissionWeights`,
historical Overwatch outputs, and credited rewards do not change. If the retained inputs are
missing or inconsistent, the effective signal becomes invalid and every subnet uses the configured
default Overwatch weight until a later finalization publishes a valid replacement. Historical
weights are never used as a fallback.

## Becoming Electable

A subnet node becomes electable only when it reaches `Active` classification.

During subnet bootstrap, initial validator nodes enter directly as Active-class nodes while the subnet is still in the registration phase - this is similar to how blockchains are required to be bootstrapped by multiple validators. After the subnet is active, new nodes enter as Queued and are admitted directly as Probation when queue maturity, capacity, and churn controls allow.

Probation requires `ProbationRounds` qualifying inclusions (default 2) and full reputation. An ordinary accepted round qualifies only when its canonical score total is nonzero and its distinct-identity support reaches the snapshotted supermajority threshold. A scored Probation node advances even if its individual score is zero; omission in such a round resets its progress. Missing, rejected, zero-total-score, and below-supermajority rounds leave progress unchanged. Quarantined nodes cannot progress.

Promotion atomically changes the node to Active, inserts it into `SubnetNodeElectionSlots`, updates the slot index and electable counters, clears probation progress, and emits `SubnetNodePromoted`. It takes effect for the next election, including one later in the same hook. It does not grant rewards or voting rights in the round that evaluated the node as Probation. Removing an Active node removes it from the election set.

## Validator Election

At the subnet's slot, the pallet randomly selects one node from the effective election set for the
new subnet epoch. If that set is empty or any candidate lacks its node-to-validator attribution,
the attempt stores no election.

Election probability is per eligible subnet node, not stake-weighted. If a validator operates multiple Active-class nodes in the same subnet, each eligible node is separately present in the election list unless removed.

## Proposing Consensus Data

The elected subnet node submits the epoch proposal with `propose_attestation`.

The proposal includes:

- score data for subnet nodes;
- optional queue priority or queue removal decisions;
- optional subnet-specific arguments.

The `propose_attestation` call must originate from the hotkey associated with the elected subnet
node. Only the elected node for the current subnet epoch can submit the proposal, and only one
proposal can be stored for a subnet epoch.

Submitting a proposal automatically records the elected validator's attestation. The successful
extrinsic call therefore records both authorship and endorsement of the submitted consensus data;
there is no separate proposal-signature or attestation-signature payload.

### Score Data

Score data is a list of `(subnet_node_id, score)` entries. Scores are produced off-chain by the subnet's own validation logic. The pallet does not decide whether a score is semantically correct for the subnet's application; it verifies whether enough eligible Active-class nodes attest to the submitted data.

Before storage, consensus data is canonicalized:

- Queued nodes and nodes whose classification is not yet effective are filtered out;
- duplicate entries for the same subnet node are collapsed to the lowest submitted score;
- score totals are checked for overflow;
- the canonical data is ordered by subnet node ID.

The score sum is later used to normalize node rewards.

## Attesting

After a proposal exists, Active-class subnet nodes can call `attest` for the same subnet epoch.

An attesting node must:

- submit the `attest` extrinsic from the hotkey associated with that subnet node;
- currently have `Active` classification;
- be part of the proposal's snapshotted validator set;
- not have attested already for that proposal.

An attestation records the attesting node ID, block, epoch progress from proposal to attestation, a reward factor, and optional attestation data. Attestation timing can affect the attesting node's reward factor if that node later receives subnet-node rewards. The optional data is not interpreted by on-chain logic; it exists for subnet-specific or off-chain coordination.

The election freezes candidate membership and every node's voting weight. Proposal submission
derives its eligible-attestor set by removing candidates currently quarantined for removal.
This set then remains fixed, so later node churn or quarantine cannot rewrite the proposal's
eligible identities or quorum denominator.

## Stake-Weighted Attestation

Consensus uses stake-weighted attestation to decide whether a proposal has enough economic support.

Percentages are represented as fixed-point values where `1e18` is 100%.

For each eligible attestor node, the pallet computes and snapshots an attestor weight during
the assigned-slot election, before the block's extrinsics:

```text
allocated_weight = validator_delegate_stake * node_allocation
```

`validator_delegate_stake` is the total delegated stake assigned to the validator identity.
`node_allocation` is the validator's percentage for that `(subnet_id, subnet_node_id)`.
Each explicit update must allocate exactly 100% across all owned nodes on existing
subnets, including queued nodes. Node and subnet removal leave the surviving percentages
unchanged, so the allocated total can fall anywhere from 0% to 100%. Unallocated stake
contributes no voting weight. The subnet owner controls the optional node-count decay
and stake-weight power applied afterward.

If the validator has multiple nodes in the same subnet, the subnet's validator node-count decay can reduce each node's effective attestor weight:

```text
effective_weight = allocated_weight / node_count ^ (1 - node_count_decay)
```

`node_count` is the number of nodes the validator owns in that subnet, with the snapshotted eligible node count used as a floor. `node_count_decay` is a subnet owner setting in the same fixed-point percentage format. The default is `1e18` (1.0), which means no decay. A lower value applies stronger reduction to validators with multiple nodes in the subnet.

### Configuring Validator Node-Count Decay

The on-chain name for this optional diminishing factor is `ConsensusValidatorNodeCountDecay`. There is no separate feature flag. The subnet owner sets or disables the policy by submitting the signed pallet extrinsic:

```text
owner_update_consensus_validator_node_count_decay(subnet_id, value)
```

The extrinsic accepts an integer `value` between `0` and `1e18`, inclusive. Convert a decimal or percentage factor before submitting it:

```text
value = decimal_factor * 1e18
      = percentage_factor * 1e16
```

- `1000000000000000000` (100%) is the default and disables decay;
- `500000000000000000` (50%) divides allocated weight by `sqrt(node_count)`;
- `0` applies the strongest decay and divides allocated weight by `node_count`.

Any value below `1e18` enables the policy, and lower values diminish a multi-node validator's effective consensus weight more strongly. A validator with only one node in the subnet is not diminished, even when the value is `0`. The setting changes only how validator delegate stake contributes to the stake-weighted quorum; it does not reduce the validator's actual delegated stake balance or change the validator-identity participation floor.

Owner updates are rate-limited by `ConsensusValidatorNodeCountDecayUpdateInterval`, which defaults to one global epoch. A successful update is scheduled for the next subnet epoch: if it is submitted in subnet epoch `S`, the live value remains unchanged for `S` and the pending value is used beginning with subnet epoch `S + 1`. This is a next-epoch boundary, not a guaranteed full epoch of elapsed notice: depending on where the call lands in `S`, activation is between roughly one block and one epoch away. The owner may replace a future schedule before it becomes effective, but cannot replace it during its activation epoch. On a later update, the pallet materializes the already-effective value before scheduling the replacement for the following subnet epoch.

The global-epoch rate limit and subnet-epoch activation delay are separate checks. Scheduling never rewrites an attestor-weight snapshot that was already stored at election.

### Configuring Per-Node Validator Stake-Weight Power

`ConsensusValidatorStakeWeightPower` is a separate, optional subnet policy. It does not depend on how many nodes a validator owns. Instead, it applies the subnet's exponent independently to each eligible node's existing effective weight after allocation and node-count decay.

The pallet first converts the existing effective weights into shares, applies the power, and then uses the powered weights in the final attestation normalization:

```text
base_share_i = effective_weight_i / sum(effective_weight of all eligible nodes)
powered_weight_i = base_share_i ^ stake_weight_power

attestation_ratio = sum(powered_weight of attesting nodes)
                  / sum(powered_weight of all eligible nodes)
```

Both normalization steps are automatic. Applying the power to shares makes the result independent of the stake unit, while the final attested-to-total division ensures the powered shares sum to 100%. No stake is transferred: diminishing a dominant node increases the other positive-weight nodes' relative consensus shares through normalization.

The subnet owner configures the exponent with:

```text
owner_update_consensus_validator_stake_weight_power(subnet_id, value)
```

`value` uses the same `1e18` fixed-point format. The default is `1000000000000000000` (1.0), so `share ^ 1` preserves the current stake-weighted result exactly and the feature has no impact unless the owner changes it. Lower powers flatten the distribution among nodes with positive effective weight:

- with positive effective weights in a 90/10 split and power `500000000000000000` (0.5), the powered values are `sqrt(0.9)` and `sqrt(0.1)`; final normalization changes their shares to 75/25;
- with power `0`, every positive base share becomes the same powered weight, so the same two nodes normalize to 50/50. A zero effective weight remains zero.

Subnet owner values must be within the inclusive `MinConsensusValidatorStakeWeightPower` and `MaxConsensusValidatorStakeWeightPower` bounds. These collective-controlled bounds default to `0` and `1e18`. A supermajority collective updates them with `set_min_max_consensus_validator_stake_weight_power(min, max)`.

Owner updates are rate-limited by `ConsensusValidatorStakeWeightPowerUpdateInterval`, which defaults to one global epoch. A supermajority collective can change that interval with `set_consensus_validator_stake_weight_power_update_interval(value)`. A successful update is scheduled for the next subnet epoch: an update submitted in subnet epoch `S` leaves the live value unchanged in `S` and becomes the effective power in `S + 1`. As with node-count decay, this means the remainder of `S`, not a guaranteed full epoch of elapsed notice. A future schedule may be replaced before activation, is locked during its activation epoch, and is materialized before a later replacement is scheduled.

The global-epoch rate limit and subnet-epoch activation delay are independent. The scheduled power is selected by the subnet epoch at election, and the resulting weight snapshot is never rewritten.

### Final Attestation Normalization

After applying node-count decay and the optional stake-weight power, the pallet automatically normalizes weights across the eligible attestor snapshot:

```text
normalized_weight = powered_weight / sum(powered_weight of all eligible attestor nodes)
attestation_ratio = sum(normalized_weight of attesting nodes)
```

Normalization is always part of stake-weighted attestation and does not require another owner call. It converts the configured weights into relative quorum shares; it does not restore the amount removed by node-count decay or move stake between accounts. When the stake-weight power is the default `1e18`, the attestation ratio is equivalently:

```text
attestation_ratio = sum(effective_weight of attesting nodes)
                  / sum(effective_weight of all eligible attestor nodes)
```

If the total snapshotted attestor weight is zero, the stake-weighted attestation ratio is zero.

Deposits, withdrawals, node-allocation updates, and node-count changes after election affect
voting power only in future rounds. Proposal-time quarantine excludes a node's frozen weight from both the
eligible set and effective denominator without deleting it from the election snapshot. The
remaining weights are summed as stored; decay and stake-weight power are not recomputed.

## Validator-Identity Participation

The pallet also enforces participation by distinct validator identities. Multiple subnet nodes
owned by the same validator identity count once. This prevents one large stake position from being
the only meaningful signal.

At least three eligible validator identities are required for normal settlement. The admin
collective controls the network-wide identity-attestation percentage stored in
`ConsensusValidatorIdentityAttestationPercentage`. Its default is 10%, and each election snapshots
the active value so an update affects newly elected rounds without changing rounds in progress.

For three eligible identities, two must attest. For larger sets, the required count is:

```text
required_identities = max(3, ceil(eligible_identity_count * identity_attestation_percentage))
```

The required count is capped at the eligible identity count. Thus the default rule requires three
of four identities, three of seventeen, four of thirty-one, and ten of one hundred. A set with
fewer than three eligible identities cannot enter normal settlement.

A proposal must satisfy both quorum checks:

- stake-weighted attestation ratio must be at least `MinAttestationPercentage`;
- the eligible set must contain at least three distinct validator identities;
- identity attestation count must be at least the required participation floor.

## The Two-Thirds Threshold

`MinAttestationPercentage` is the runtime-level stake-weighted consensus threshold. Its current
value is `0.666666666666666666e18`, the fixed-point representation of two-thirds.

A proposal with attestation below this threshold is not in consensus, even if the proposer
submitted validly. When the stake-weighted threshold fails, rewards are skipped and the pallet
computes the elected proposer's direct-stake penalty from the selected normalized quorum shortfall.

The validator-identity participation requirement can also fail independently. If either
participation threshold fails, the epoch is treated as not in consensus.

## Supermajority Threshold

Some actions require a stronger signal than the normal two-thirds consensus threshold. The
runtime-level `SuperMajorityAttestationRatio` is currently `0.875e18`, or 87.5%.

The same snapshotted threshold supplies two separate supermajority gates:

- queue prioritization or removal requires the **stake-weighted** attestation ratio to be at least
  the threshold;
- proposal-derived reputation-score and Probation-to-Active classification changes require the
  **distinct-validator-identity** attestation ratio to be at least the threshold.

Equality qualifies for both gates. The identity ratio is:

```text
identity_attestation_ratio =
  unique eligible validator identities that attested
  / unique eligible validator identities
```

The eligible nodes and their parent validator identities are fixed by the proposal-time snapshot,
while the threshold comes from the elected round's policy snapshot. Multiple attesting nodes owned
by one validator identity contribute one identity to the numerator. The proposer's automatic
attestation contributes its identity once. A proposal meeting this identity gate is
**identity-verified**. The identity ratio gates reputation-score and classification consequences; it
does not replace either normal consensus quorum and does not gate rewards.

## Inflation and subnet emission budget

The inflation mechanism defines one annual budget for the foundation and subnet rewards. It is
independent of subnet count, node count, and node utilization. Network demand therefore does not
change the issuance schedule.

For global epoch `E`, let `Y = floor(E / EpochsPerYear)`. The annual schedule is the integer
recurrence:

```text
annual_emissions(0) = max(initial_annual_emissions, terminal_annual_emissions)
annual_emissions(Y) = max(
  terminal_annual_emissions,
  floor(annual_emissions(Y - 1) * 90 / 100)
) for Y > 0
```

The current source placeholders are 100,000 tokens initially, a 75,000-token terminal floor, and
90% retention, corresponding to 10% geometric decay after each full year. The two token amounts
can be finalized before launch without changing the formula.

The annual budget is split before subnet weighting:

```text
annual_foundation_emissions = floor(annual_emissions(Y) * 5 / 100)
annual_subnet_emissions = annual_emissions(Y) - annual_foundation_emissions

epoch_foundation_emissions = floor(annual_foundation_emissions / EpochsPerYear)
epoch_subnet_emissions = floor(annual_subnet_emissions / EpochsPerYear)
```

All calculations use deterministic integer arithmetic. The foundation allocation is 5% before
indivisible atomic-unit rounding and has no separate term or time-based cutoff. Dividing the two
annual pools independently can leave at most one atomic unit of the per-epoch budget unissued. The
remaining subnet budget is subsequently normalized across eligible subnets and distributed by the
existing owner, delegate, and consensus-weight rules. The elected proposer's configured base
validator reward is separate from this decaying budget.

Normalized subnet weights are cumulatively capped at 100%, so floating-point normalization cannot
allocate more than the subnet emissions budget.

These values are issuance ceilings, not a promise that the full budget is minted. If an epoch has
no eligible subnet emission weights, neither the subnet allocation nor the foundation allocation is
issued, and there is no carry-forward.

## Rewards

For an allocated submitted round at settlement, the subnet is in consensus when both quorum checks
pass.

The elected proposer can receive the base validator reward, scaled by its proposal timing factor. Earlier proposals receive a better factor than late proposals.

Subnet rewards are then calculated from the subnet's emission weight. The reward flow is:

- the subnet owner reward is paid;
- the subnet delegate-stake reward pool receives its configured share;
- the remaining subnet-node rewards are distributed by normalized consensus score;
- a validator delegate stake pool with existing shares first receives its configured percentage
  of that validator's node reward;
- a configured delegate account then receives its percentage of the remaining node reward;
- the final remainder is added to node stake.

For each scored Active-class node:

```text
node_score_share = node_score / total_score
node_reward = subnet_node_rewards * node_score_share * reward_factor
```

If the canonical score sum is zero but consensus is reached, the round can still pay its eligible
proposer bonus, owner reward, and active subnet delegate pool. It pays no score-based node rewards.
Failed financial credits enter the shared retry queue; the round itself still finalizes.

## Reputation Updates

Settlement of accepted rounds also drives subnet and node reputation, even with zero reward allocation.

When consensus succeeds, proposal contents affect reputation scores only if the proposal is
identity-verified. At or above the snapshotted identity-supermajority threshold:

- subnet reputation can increase when its existing minimum-node precondition is met, scaled by the
  distinct-identity support ratio rather than stake support;
- `included_increase` can increase the reputation of nodes present in the score vector;
- `absent_decrease` can decrease nodes omitted from that vector and reset an omitted Probation
  node's progress in an ordinary, nonzero-total-score round;
- `below_min_weight_decrease` can decrease scored Active-class nodes below the configured
  score-share threshold;
- Probation nodes present in an ordinary, nonzero-total-score round can advance their progress
  toward Active classification; promotion also requires full reputation;
- scored Active-class nodes without their own attestation can receive the full configured
  `non_attestor_decrease`.

These are full configured factors except for the subnet increase, whose existing multiplier is
now the identity-support ratio. They are not strengthened by stake concentration or by identity
support above the gate. Identity deduplication controls the gate only: reputation, score-vector
presence, score share, attestation duty, and classification remain node-level. A non-attesting or
omitted sibling can therefore be penalized even when another node owned by the same validator
attested.

An accepted proposal between the ordinary quorum and the identity-supermajority gate can still
distribute rewards, but its subjective score vector is neutral for reputation scores and
Probation-to-Active classification.
Queue actions remain independently stake-supermajority gated. Queue admission,
minimum-reputation removal, and other objective lifecycle checks remain independent of
identity verification. The existing zero-score early return also remains: it skips the per-node
distribution loop.

When consensus fails:

- subnet reputation decreases only below the strong-rejection identity threshold;
- the elected proposer loses node reputation only when distinct validator-identity support is
  strictly below the round's snapshotted strong-rejection threshold;
- every attesting node, including the proposer's automatic attestation, loses node reputation only
  when distinct validator-identity support is strictly below the round's snapshotted
  strong-rejection threshold;
- nodes that fall below the minimum reputation can be removed.

All submitted-proposal reputation decreases use the same identity shortfall:

```text
identity_shortfall =
  1 - identity_attestation_ratio / strong_rejection_threshold
```

At the threshold the loss is zero; below it, each configured maximum factor is multiplied by the
shortfall and reaches full severity at 0% identity support. A proposal rejected only because of
stake support therefore causes no reputation loss when identity support is at or above the
round's snapshotted strong-rejection threshold, although its existing proposer economic penalties
still apply. Several owner-controlled factors are resolved for the evaluated subnet epoch so later
parameter changes do not rewrite the round.

## Penalties and Slashing

For an allocated submitted round at settlement, if either quorum fails, rewards are skipped. The
ordinary direct-stake penalty uses the worse normalized ratio shortfall among the failed stake and
validator-identity participation thresholds.

The shortfall is calculated against the failed threshold:

```text
shortfall = 1 - actual_ratio / required_ratio
```

The selected failure ratio and threshold drive the direct-stake penalty only. Submitted-proposal
node and subnet reputation losses instead use the distinct-identity strong-rejection curve.

The minimum eligible identity-set size is a separate rejection condition, but it does not create
an artificial ratio shortfall. If every identity in an undersized eligible set attests and the
stake quorum passes, settlement is rejected while the direct node stake remains unchanged.

The stake slash is:

```text
base_slash = node_stake * BaseSlashPercentage
slash_amount = min(MaxSlashAmount, base_slash * shortfall)
```

By default, `BaseSlashPercentage` is 3.125%. `MaxSlashAmount` caps any single direct-node slash.

Only the elected subnet node's direct stake can be slashed. Validator identities organize
ownership across nodes; their delegate pools and other nodes' stake are unaffected by this penalty.

`StrongRejectionThreshold` separately governs submitted-proposal reputation decreases for the
subnet, proposer node, and supporting attestors. It defaults to one-third and uses distinct
validator-identity support. The proposal snapshot fixes the eligible identity denominator. Each
identity with one or more attesting nodes counts once, including the proposer through its
automatic attestation.

The proposer-role decrease uses the subnet's snapshotted `validator_non_consensus_decrease` as its
maximum loss factor. The supporter decrease uses the separately snapshotted
`non_consensus_attestor_decrease`:

```text
identity_support = distinct attesting validator identities
  / distinct eligible validator identities
identity_shortfall = 1 - identity_support / strong_rejection_threshold
proposer_reputation_loss = current_reputation
  * validator_non_consensus_decrease
  * identity_shortfall
supporter_reputation_loss = current_reputation
  * non_consensus_attestor_decrease
  * identity_shortfall
```

Both curves are zero at the strict threshold and reach their respective configured maximum
percentages at 0% identity support. At or above the threshold, a failed submitted proposal does not
apply either node-reputation decrease. Below it, the elected proposer first receives the
proposer-role decrease. Every attesting node then receives the supporter decrease; this includes
the proposer because proposal submission creates its automatic attestation. If several nodes
belonging to one validator identity attest, that identity still counts once when calculating
support, but every attesting node is processed. The attestor rule does not slash those nodes'
direct stake or validator delegate pools; proposer economic slashing remains role-specific. For
the proposer, the supporter decrease is applied to the reputation remaining after the
proposer-role decrease, and the minimum-reputation removal check runs after both.

The supermajority collective can update the reputation threshold with
`set_strong_rejection_threshold(threshold)`. The threshold must remain above zero and below
`MinAttestationPercentage`; each elected round retains its own immutable policy snapshot.

Election creates no stake withdrawal lock. Direct node withdrawals remain subject to ownership,
live-node minimum stake, rate limits, and unbonding rules. Slashes use the election-time principal
and are capped by the stake still present at settlement. Validator delegate-pool operations
remain available and cannot change the round's already frozen attestor weights.

If a node slash cannot be applied safely, its deduction rolls back and the fixed penalty enters
`PendingConsensusOperations`. Only that unpaid amount is reserved against withdrawal until it
is paid or expires. New slashes exclude existing active reservations. `SubnetNodeSlashFailed`
records the reason; reputation processing and settlement continue. The shared queue retries
financial operations during `on_idle`, after history cleanup, with a fixed 100,800-block deadline.
Retries do not re-evaluate consensus or apply reputation penalties again. See [REWARDS.md](REWARDS.md).

Only a strongly identity-rejected submitted proposal decreases the subnet, the proposer node under
`validator_non_consensus_decrease`, and each recorded attestor under
`non_consensus_attestor_decrease`. All use the identity-support curve above. The proposer is
included among attestors through automatic attestation. Attestors receive no attestor-specific
economic slash. If a node's reputation falls below the subnet's minimum, it can be removed from
the active subnet and election set.

If no proposal is submitted for an allocated elected round when it reaches settlement, the pallet
treats the attestation rate as 0% for the node-stake slash. It does not apply the
submitted-proposal strong-rejection reputation curves. The objective `validator_absent_decrease`
and `ValidatorAbsentSubnetReputationFactor` penalties apply exactly once. There is no proposal
content, attestor set, or successful consensus data to reward.

## Queue Decisions

The proposer can include two optional queue decisions:

- prioritize a queued node by moving it to the front of the queue;
- remove a queued node that has passed the queue immunity period.

These decisions are validated when submitted. During allocated settlement they are executed only
if the proposal's stake-weighted attestation ratio is at least the snapshotted supermajority
threshold. This queue gate remains stake-weighted and is independent of the distinct-identity gate
for proposal-derived reputation scores and classification.

Queue duration and immunity changes become effective at the next subnet epoch. Both periods use the same strict elapsed-period boundary:

```text
period_has_elapsed = start_epoch + configured_epochs < evaluated_subnet_epoch
```

Equality is still the final waiting or immune epoch. With equal queue-duration and immunity values, the node becomes admission-eligible by duration no later than removal becomes valid. Actual admission can still wait for subnet capacity and churn cadence. Saturating epoch arithmetic keeps an overflowed deadline from becoming prematurely eligible.

## Consensus Boundaries

On-chain consensus verifies participation, stake-weighted agreement, validator-identity breadth,
score normalization, reward distribution, and penalties. It does not run the subnet's off-chain
evaluation logic itself.

Each subnet is responsible for defining how its nodes produce scores and how validators decide whether to attest. The chain enforces the economic result once enough eligible Active-class nodes attest under the configured thresholds.

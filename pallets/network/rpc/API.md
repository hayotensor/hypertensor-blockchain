# Network JSON-RPC v1

This is the clean, typed network RPC contract. It intentionally has no legacy aliases and does not
return SCALE-encoded response blobs.

Validator identity metadata is stored in `Network.ValidatorMetadata(validatorId)`, separately
from the operational `Network.ValidatorsData(validatorId)` record. Validator RPC responses
continue to include the optional `identity` field by combining these records. A missing metadata
entry means `identity: null`; an explicitly stored identity with all fields absent remains an
identity object. Clients querying storage directly must use the separate map. This is the
prelaunch storage layout; no migration or fallback to the previous embedded identity is provided.

Live node networking and descriptive fields are stored in
`Network.SubnetNodeMetadata(subnetId, subnetNodeId)`. Its `NodeMetadata` value contains
`peer_info`, `bootnode_peer_info`, `client_peer_info`, `unique`, and `non_unique`, with the same
field limits as the registration and update calls. A missing entry means all five fields are
absent. An explicitly present empty byte vector remains distinct from an absent field.

The raw `SubnetNodesData` and `QueuedSubnetNodesData` values now contain only `id`,
`validator_id`, and `classification`, in that order. `SubnetNodeQueue` is an ordered vector of
the same compact records. The metadata map uses `Identity` for both `u32` keys and `OptionQuery`.
One entry survives the transition from Queued to Probation to Active; quarantine retains it.
Individual-node removal defers its deletion in `NodeMetadataCleanupQueue`. Whole-subnet removal
immediately deletes `SubnetsData` and schedules all remaining operational and metadata records in
`RemovedSubnetCleanupQueue`. RPCs hide removed-subnet nodes immediately, even before idle cleanup.
Direct storage clients must verify the parent `SubnetsData` entry and join metadata with an existing
operational node record. Residual node records alone do not establish live membership. The retained
node-to-validator ownership and stake records continue to support withdrawals.

Node metadata remains available in RPC and contract responses. `SubnetNodeRegistered`
reports `subnet_id`, `subnet_node_id`, `validator_id`, `coldkey`, the optional `hotkey`
override, initial `stake`, and actual `burn_amount`. Query the node's metadata at the
registration block for its networking and descriptive fields.
Historical `ConsensusSubnetNode` snapshots retain proposal-time classification.
Attestation classifications use the three-state schema below.
Matrix has one admitted state and uses `active` in the shared node response.
Its `classification.startEpoch` is the first epoch in which it can score, receive
scores, and earn rewards; new nodes joining an active subnet start next epoch.
Matrix rounds store `MatrixNode { id, validator_id }` without classifications.
Subnet information includes `matrixNodeImmunityEpochs` (`10` by default for Matrix,
`null` for Attestation). Owners can set 1–100 epochs, bounded by runtime constants
`MinMatrixNodeImmunityEpochs` and `MaxMatrixNodeImmunityEpochs`. Native
`MatrixRounds` stores the frozen `immune_nodes` set and `policy.node_immunity_epochs`;
these govern automatic removal for that entire round. The roster hash still covers
only `MatrixNode` identities. See the Matrix guide for epoch boundaries and overrides.

Node `classification.nodeClass` is `queued`, `probation`, or `active`; SCALE and contract
codes are 0, 1, and 2 respectively. Subnet lifecycle states are `registered` and `active` (codes 0 and 1). Node information
exposes `probationProgress`; subnet configuration exposes the configured `probationRounds`;
consensus policy exposes its snapshotted `probationRounds`.
Matrix returns zero for `probationProgress`, `probationRounds`, and the unused
`included_increase` factor. Both mechanisms retain the policy captured when a round opens.
Attestation probation progress counts consecutive qualifying inclusions, not elapsed epochs. It
advances only on ordinary accepted nonzero-total-score rounds with identity supermajority;
endorsed omission resets it. Other non-qualifying rounds leave it unchanged.
A zero-score entry still counts in a nonzero-total-score round. Promotion additionally
requires full reputation. Probation nodes earn no node-related rewards and cannot vote.

For `queued` nodes, `classification.startEpoch` is a logical queue epoch, not an ordinary
subnet epoch. At the same queried block, freeze the block number at `NetworkPauseStartBlock`
if present, subtract `TotalNetworkPausedBlocks`, then apply the subnet slot offset and epoch
length. Paused blocks contribute no queue age. Admission maturity and removal immunity are
evaluated at subnet-slot boundaries, not at later proposal blocks within the round.
Admission replaces this timestamp with the ordinary subnet epoch for `probation`/`active`.
The cumulative pause counter includes only actual paused blocks, excluding registration's
extra grace epoch; historical reads must use the counter and marker at the requested block.

`totalAdmittedNodes` counts Probation and Active nodes occupying subnet capacity.
`totalElectableNodes` is the separate physical Attestation election-candidate count; eligibility
resolution excludes pending removals. Matrix subnets report zero and their nodes have
`nodeSlotIndex: null`; Matrix membership and health checks use admitted-node storage and counts.
`network_getSubnetValidatorNodes` lists Attestation candidates and returns an empty page for Matrix;
use `network_getSubnetNodes` or the frozen `MatrixRounds` roster for Matrix participants.
Bootnode results expose `admittedNodes`, and historical proposal
results expose `admittedSubnetNodeIds`, both covering Probation and Active nodes.
Storage uses `TotalAdmittedSubnetNodes`, `TotalAdmittedNodes`, `SubnetNodeProbationProgress`,
and `ProbationRounds`. Quarantine uses
`PendingAdmittedNodeRemovals` and `PendingQueuedNodeRemovals`. Admission emits
`SubnetNodeAdmitted`; promotion emits `SubnetNodePromoted`.

Owner consensus settings in subnet information report the current configuration. Each election
captures those settings for its new round; read `network_getConsensusRound` for the policy governing
an already elected round. Reputation factors, reputation thresholds, probation rounds, queue
immunity, delegate reward percentage, node-count decay, and stake-weight power have no pending RPC
fields. Registration queue duration still exposes `pendingSubnetNodeQueueEpochs`, and ownership
transfer still exposes `pendingOwner`.

`Network.SubnetConsensusSubmission(subnetId, subnetEpoch)` stores `weight_sum: u128`
and `eligible_validator_identity_count: u32` at the end of its `ConsensusData`. The runtime computes these immutable summaries
from the validated proposal scores and the final eligible-identity map after quarantine
filtering. Attestations change only votes; settlement reuses the summaries while computing
actual participation and checking live payment/removal state. Direct storage readers must
use the current runtime metadata; RPC response types and Solidity interfaces define the public fields.
This prelaunch layout has no migration, legacy reader, or malformed-storage repair fallback.

## Wire conventions

- `u128` values (balances, shares, fixed-point percentages, weights, and reputation) are decimal
  JSON strings, for example `"1000000000000000000"`.
- Arbitrary byte fields are lowercase, `0x`-prefixed hex strings. `H256` values
  use their standard `0x`-prefixed JSON forms.
- Enums and object fields use `camelCase`.
- Optional entity and historical-round lookups return `null` when the requested record does not
  exist. Methods with non-optional page or status results return a domain error when their parent
  subnet or validator does not exist. Invalid page limits and inconsistent stored snapshots are
  also JSON-RPC errors.
- The RPC surface does not enumerate unbounded user-generated collections. Validator identity
  enumeration, account delegation-position discovery, and Overwatch commit/reveal history belong
  in archive-node storage queries or an external indexer. Direct entity lookups and selected
  protocol-bounded current collections remain available.
- Every method accepts an optional `at` block hash as its final parameter. If omitted, the node's
  best block is used.

## Pagination

Paged methods accept `{ "cursor": null, "limit": 50 }`. `limit` must be in `1..=100`.

`nextCursor` is an exclusive, opaque continuation token. Pass it back unchanged. Continue until it
is `null`. To obtain a consistent multi-page snapshot, resolve a block hash first and pass that
same `at` hash to every request in the traversal.

Validator-wide node, stake, and allocation collections are protocol-bounded to at most 512 entries
per validator identity, while their JSON responses remain paged to at most 100 entries.

`network_getValidatorNodeAllocations` reports stored percentages. After a node leaves, its
share stays unused and the remaining percentages can total less than 100%. Entries for a
deleted subnet can persist until the validator next registers a node, removes one, or updates
allocations. Use `network_getValidatorNodes` at the same block to determine which nodes to
include in a new 100% allocation, including queued nodes.

Subnet lists contain only the live protocol-bounded subnet set. `network_getSubnetNodes` contains
only admitted Probation and Active nodes and excludes the registration queue; the runtime ceiling is 512 admitted nodes per
subnet. `network_getBootnodes` is unpaged and returns two separately bounded arrays: up to 256
official subnet bootnodes and bootnode endpoints advertised by up to 512 admitted subnet nodes.
Overwatch membership is capped at 64. `network_getSubnetInfo` deliberately omits the registration
validator whitelist and registration tracking maps.

## Excluded collections

The API intentionally has no methods that enumerate all validator identities, account subnet/node/
validator delegation positions, or Overwatch commit/reveal history. Those collections can grow with
user activity or historical churn and must be queried through archive-node storage or an external
indexer. The API also omits registration queues, even though each subnet queue is bounded by its
`MaxRegisteredNodes` setting and the runtime's corresponding upper bound. Point lookups such as
validator and admitted or queued subnet-node information remain available.

## Methods

| Method | Parameters before optional `at` | Result |
| --- | --- | --- |
| `network_getSubnetInfo` | `subnetId` | Subnet details or `null` |
| `network_getSubnets` | `page` | Page of subnets |
| `network_getSubnetNodeInfo` | `subnetId`, `subnetNodeId` | Node details or `null` |
| `network_getSubnetNodes` | `subnetId`, `page` | Page of admitted subnet nodes (maximum 512) |
| `network_getBootnodes` | `subnetId` | Official and admitted-node bootnodes or `null` |
| `network_getValidatorInfo` | `validatorId` | Validator identity/economic summary or `null` |
| `network_getValidatorByColdkey` | `coldkey` | Validator summary or `null` |
| `network_getValidatorByHotkey` | `hotkey` | Validator summary or `null` |
| `network_getValidatorNodes` | `validatorId`, `page` | Page of nodes canonically owned by a validator |
| `network_getValidatorNodeStakes` | `validatorId`, `page` | Page of the validator's node stake balances |
| `network_getValidatorNodeAllocations` | `validatorId`, `page` | Page of validator-delegate-pool node allocations |
| `network_getConsensusRound` | `subnetId`, `subnetEpoch` | Election/policy snapshot and current proposal state, or `null` |
| `network_getSubnetValidatorNodes` | `subnetId`, `page` | Current effective validator-node page |
| `network_getSubnetEpochStatus` | `subnetId` | Current phase, timing, election, and proposal status |
| `network_getOverwatchNodeInfo` | `overwatchNodeId` | Active Overwatch member details or `null` |
| `network_getOverwatchNodes` | `page` | Page of active Overwatch members |
| `network_getEffectiveOverwatchSignalMeta` | none | Latest effective signal source epoch, revision, and validity |
| `network_getEffectiveOverwatchSubnetWeight` | `subnetId` | Raw-entry presence/value and resolved weight used for future emissions |

The effective Overwatch point lookup reports `rawWeightExists` separately so a stored zero is not
confused with a missing entry. For a valid raw entry, `resolvedWeight` applies the current
Overwatch factor and caps the result at Q18. It uses the protocol default directly when no valid
signal or no raw entry exists. Historical epoch weights remain available through pallet storage
and are not rewritten when active membership changes.

`network_getSubnetValidatorNodes` means the current effective candidate set, not nodes that have
attested. It includes eligible Active-class nodes and excludes pending removals. Actual
proposal-time eligibility and attestations are exposed by `network_getConsensusRound`.

The consensus-round result preserves the elected node and validator identity,
complete candidate snapshot, delegate balance, and policy at election. Once submitted, the
proposal-time eligible-attestor snapshot is also fixed, but the recorded attestation entries can
accumulate while that round remains open. After the round closes, the result is historical. It does
not reconstruct old rounds from current node metadata.

Attestor weights are computed and stored at election, before the assigned-slot block's
extrinsics. Proposal `eligibleAttestors[].weight` reports those frozen values even if delegation
or allocation changes before submission. Proposal-time quarantine removes nodes from the
eligible-attestor list and effective quorum denominator, while retaining their entries in the
election's storage snapshot. Later quarantine does not rewrite proposal eligibility. An elected
round with a missing or inconsistent weight snapshot returns `InconsistentState`, including
before proposal submission.

Global `Network.unpause` cancels all unsettled rounds from before or in its block.
`network_getSubnetEpochStatus` hides the cancelled election/proposal and reports
`withinProposalAttestationWindow: false` until the next local round; it also hides
work while `NetworkPaused` is true. `network_getConsensusRound` retains historical
elections and proposals. Its `Elected`/`Proposed` status describes the recorded
submission stage, not a payout outcome; `ConsensusRoundCancelled` events identify
cancelled settlement. New elections resume at each eligible subnet's next slot.

For pending subnets, `registrationEpoch` is a logical timing anchor. Global resume shifts it
by `resume_epoch - pause_epoch + 1`, including an extra epoch for partial-epoch time even on
a same-block pause/unpause. This shifts the minimum activation time and both registration/enactment
deadlines and can restore a recently expired window. Re-read it after resume before calculating
deadlines. Unpause while already running adds no extension.

## Errors

| Code | Meaning |
| --- | --- |
| `-32602` | Invalid parameters; the network adapter uses this for a page limit outside `1..=100` |
| `-32001` | Runtime API invocation failed at the selected block |
| `-32010` | Network domain error, such as a missing parent entity or inconsistent state |

Domain errors include a typed JSON value in the error `data` field.

Accounts use the SDK `AccountId32` type and serialize as SS58 strings.

### Matrix consensus

Subnet information can report `consensusMechanism: "matrix"`. The existing
`network_getConsensusRound` response remains Attestation-specific and returns no
round for Matrix. Matrix subnets do not advertise an attestation window. Read
`MatrixRounds`, `MatrixRows`, `MatrixResults`, and `MatrixCommitments` through runtime
metadata at a consistent block hash. `MatrixConfig` is one network-wide storage
value with no subnet key and no pending counterpart. Governance updates it
immediately; it contains only `accuracy_weight`, `accuracy_error_threshold`, and
`commit_phase_percentage`. Owner voting requests are stored separately in
`SubnetMatrixVotingParameters(subnet_id)` with inclusive collective bounds in
`MatrixVotingLimits`. Subnet-info `consensusValidatorNodeCountDecay` and
`consensusValidatorStakeWeightPower` report the effective bounded owner values.
Round records retain their separate `parameters`, `voting`, and `stake` snapshots;
owner or governance changes never modify open rounds.
Each `MatrixRounds(subnet_id, subnet_epoch)` record includes `roster_hash`,
computed from its sorted, frozen `nodes` when the round opens. Clients can use
that stored hash in their commitments or derive the same value from `nodes`.
Reveals use the hash for the submitted epoch, even if live membership changes.
The sorted `nodes` entries are the sole stored node-to-validator identity mapping;
there is no `identities` field. Read each entry's `id` and `validator_id`, including
entries with zero voting weight. Clients must use the current runtime metadata
for this SCALE layout. The roster encoding and commitment hash format are unchanged.
See the [Matrix protocol](../src/consensus/matrix/README.md) for fields and phases.

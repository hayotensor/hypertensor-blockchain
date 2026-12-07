use crate::*;
use codec::{Decode, DecodeWithMemTracking, Encode};
use scale_info::TypeInfo;

/// The encoding bound is stable when governance lowers the admission cap, so stored
/// rows and commitments from an already-open round remain readable and revealable.
pub type MatrixScores<T> =
    BoundedVec<SubnetNodeConsensusData, <T as Config>::MaxMatrixSubnetNodesUpperBound>;

/// Only the service-reputation factors consumed by Matrix settlement.
#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixServiceReputationFactors {
    pub absent_decrease: u128,
    pub below_min_weight_decrease: u128,
}

impl From<SubnetReputationFactors> for MatrixServiceReputationFactors {
    fn from(factors: SubnetReputationFactors) -> Self {
        Self {
            absent_decrease: factors.absent_decrease,
            below_min_weight_decrease: factors.below_min_weight_decrease,
        }
    }
}

impl Default for MatrixServiceReputationFactors {
    fn default() -> Self {
        SubnetReputationFactors::default().into()
    }
}

/// Immutable reward and service-reputation policy for one Matrix round.
/// Voting transformations remain in MatrixParameters; accuracy policy in MatrixReputation.
#[derive(
    Default, Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo,
)]
pub struct MatrixPolicySnapshot {
    pub subnet_owner_percentage: u128,
    pub subnet_delegate_stake_rewards_percentage: u128,
    pub in_consensus_subnet_reputation_factor: u128,
    pub min_subnet_nodes: u32,
    /// Number of eligible subnet epochs protected from automatic removal.
    pub node_immunity_epochs: u32,
    pub min_subnet_node_reputation: u128,
    pub min_weight_decrease_reputation_threshold: u128,
    pub reputation_factors: MatrixServiceReputationFactors,
}

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixParameters {
    pub accuracy_weight: u128,
    /// Q18 absolute score error giving zero per-target accuracy (tau), in (0, Q].
    pub accuracy_error_threshold: u128,
    /// Q18 fraction of the subnet epoch reserved for commits.
    pub commit_phase_percentage: u128,
    /// Q18 sibling-node weight decay; Q leaves allocated stake unchanged.
    pub validator_node_count_decay: u128,
    /// Q18 power applied to allocated voting stake; Q is linear, zero is equal weight.
    pub validator_stake_weight_power: u128,
}

impl MatrixParameters {
    pub(crate) fn is_valid(&self) -> bool {
        let q = PERCENTAGE_FACTOR_U128;
        self.accuracy_weight <= q
            && self.accuracy_error_threshold > 0
            && self.accuracy_error_threshold <= q
            && self.commit_phase_percentage > 0
            && self.commit_phase_percentage < q
            && self.validator_node_count_decay <= q
            && self.validator_stake_weight_power <= q
    }

    pub(crate) fn commit_blocks(&self, epoch_length: u32) -> Option<u32> {
        let blocks = (U256::from(epoch_length) * U256::from(self.commit_phase_percentage)
            / U256::from(PERCENTAGE_FACTOR_U128))
        .as_u32();
        (blocks > 0 && blocks < epoch_length).then_some(blocks)
    }
}

/// A Matrix participant has one admitted state; the round freezes only its identity.
#[derive(Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixNode {
    pub id: u32,
    pub validator_id: u32,
}

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixRound<Hash> {
    pub start_block: u32,
    pub reveal_block: u32,
    pub end_block: u32,
    /// Sorted, unique roster: the authority for participant IDs and validator ownership.
    pub nodes: Vec<MatrixNode>,
    /// Hash of the SCALE-encoded, sorted `nodes`, computed once when this round
    /// opens. Off-chain commitments and on-chain reveals use this frozen value.
    pub roster_hash: Hash,
    /// Protection frozen at round opening. These nodes still score, earn and update reputation.
    pub immune_nodes: BTreeSet<u32>,
    pub stake: ConsensusAttestorWeightSnapshot,
    pub policy: MatrixPolicySnapshot,
    pub parameters: MatrixParameters,
    /// Owner policy after collective bounds, frozen independently of the algorithm.
    pub reputation: MatrixReputation,
}

impl<Hash> MatrixRound<Hash> {
    /// Find a participant in the immutable, node-ID-sorted roster, including zero-weight nodes.
    pub(crate) fn node(&self, id: u32) -> Option<&MatrixNode> {
        self.nodes
            .binary_search_by_key(&id, |node| node.id)
            .ok()
            .map(|index| &self.nodes[index])
    }

    /// Partial, sorted target lists accept the full u128 score range. Empty means abstention;
    /// an explicit zero is an assessment. Both reveal and settlement use this contract.
    pub(crate) fn valid_scores(&self, scorer: u32, scores: &[SubnetNodeConsensusData]) -> bool {
        scores
            .windows(2)
            .all(|pair| pair[0].subnet_node_id < pair[1].subnet_node_id)
            && scores.iter().all(|score| {
                score.subnet_node_id != scorer && self.node(score.subnet_node_id).is_some()
            })
    }
}

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub enum MatrixOutcome {
    Accepted,
    NoScores,
    Cancelled,
}

#[derive(Default, Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixNodeResult {
    pub performance: u128,
    /// At least one other node with positive voting weight assessed this node.
    /// True even for an explicit zero score; false for an unavailable assessment.
    pub has_received_assessment: bool,
    /// Mean clipped quadratic quality over targets with an independent reference.
    pub accuracy: u128,
    /// Distinguishes zero accuracy from an unavailable independent reference.
    pub has_accuracy_reference: bool,
    pub weight: u128,
}

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixResult {
    pub outcome: MatrixOutcome,
    pub revealed_weight: u128,
    pub revealed_nodes: u32,
    pub nodes: BTreeMap<u32, MatrixNodeResult>,
}

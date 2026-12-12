//! Immutable policy used only by Attestation elections and settlement.
use crate::*;
use codec::{Decode, Encode};

/// Immutable rules governing one elected Attestation round.
#[derive(
    Default,
    Encode,
    Decode,
    codec::DecodeWithMemTracking,
    Copy,
    Clone,
    PartialEq,
    Eq,
    Debug,
    scale_info::TypeInfo,
)]
pub struct AttestationPolicySnapshot {
    pub min_attestation_percentage: u128,
    pub super_majority_attestation_ratio: u128,
    pub base_validator_reward: u128,
    pub subnet_owner_percentage: u128,
    pub validator_reward_k: u64,
    pub validator_reward_midpoint: u128,
    pub attestor_reward_exponent: u64,
    pub attestor_min_reward_factor: u128,
    pub base_slash_percentage: u128,
    pub max_slash_amount: u128,
    pub strong_rejection_threshold: u128,
    pub validator_absent_subnet_reputation_factor: u128,
    pub in_consensus_subnet_reputation_factor: u128,
    pub not_in_consensus_subnet_reputation_factor: u128,
    pub min_subnet_nodes: u32,
    pub validator_identity_attestation_percentage: u128,
    pub min_subnet_node_reputation: u128,
    pub min_weight_decrease_reputation_threshold: u128,
    pub subnet_delegate_stake_rewards_percentage: u128,
    pub consensus_validator_node_count_decay: u128,
    pub consensus_validator_stake_weight_power: u128,
    pub probation_rounds: u32,
    pub queue_immunity_epochs: u32,
    pub reputation_factors: SubnetReputationFactors,
}

impl<T: Config> Pallet<T> {
    /// Capture current configuration for the round being elected. Existing rounds retain their policy.
    pub fn attestation_policy_snapshot(subnet_id: u32) -> AttestationPolicySnapshot {
        AttestationPolicySnapshot {
            min_attestation_percentage: T::MinAttestationPercentage::get(),
            super_majority_attestation_ratio: T::SuperMajorityAttestationRatio::get(),
            base_validator_reward: BaseValidatorReward::<T>::get(),
            subnet_owner_percentage: SubnetOwnerPercentage::<T>::get(),
            validator_reward_k: ValidatorRewardK::<T>::get(),
            validator_reward_midpoint: ValidatorRewardMidpoint::<T>::get(),
            attestor_reward_exponent: AttestorRewardExponent::<T>::get(),
            attestor_min_reward_factor: AttestorMinRewardFactor::<T>::get(),
            base_slash_percentage: BaseSlashPercentage::<T>::get(),
            max_slash_amount: MaxSlashAmount::<T>::get(),
            strong_rejection_threshold: StrongRejectionThreshold::<T>::get(),
            validator_absent_subnet_reputation_factor:
                ValidatorAbsentSubnetReputationFactor::<T>::get(),
            in_consensus_subnet_reputation_factor: InConsensusSubnetReputationFactor::<T>::get(),
            not_in_consensus_subnet_reputation_factor:
                NotInConsensusSubnetReputationFactor::<T>::get(),
            min_subnet_nodes: MinSubnetNodes::<T>::get(),
            validator_identity_attestation_percentage:
                ConsensusValidatorIdentityAttestationPercentage::<T>::get(),
            min_subnet_node_reputation: MinSubnetNodeReputation::<T>::get(subnet_id),
            min_weight_decrease_reputation_threshold:
                SubnetNodeMinWeightDecreaseReputationThreshold::<T>::get(subnet_id),
            subnet_delegate_stake_rewards_percentage:
                SubnetDelegateStakeRewardsPercentage::<T>::get(subnet_id),
            consensus_validator_node_count_decay: ConsensusValidatorNodeCountDecay::<T>::get(
                subnet_id,
            ),
            consensus_validator_stake_weight_power: ConsensusValidatorStakeWeightPower::<T>::get(
                subnet_id,
            ),

            probation_rounds: ProbationRounds::<T>::get(subnet_id),
            queue_immunity_epochs: QueueImmunityEpochs::<T>::get(subnet_id),
            reputation_factors: SubnetReputationFactorsConfig::<T>::get(subnet_id),
        }
    }
}

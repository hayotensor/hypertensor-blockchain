//! The small interfaces needed by shared reward and voting arithmetic.
//! Policy construction and storage belong to each consensus mechanism.
use crate::*;

pub trait RewardPolicy {
    fn subnet_owner_percentage(&self) -> u128;
    fn subnet_delegate_stake_rewards_percentage(&self) -> u128;
}

impl RewardPolicy for AttestationPolicySnapshot {
    fn subnet_owner_percentage(&self) -> u128 {
        self.subnet_owner_percentage
    }
    fn subnet_delegate_stake_rewards_percentage(&self) -> u128 {
        self.subnet_delegate_stake_rewards_percentage
    }
}

impl RewardPolicy for MatrixPolicySnapshot {
    fn subnet_owner_percentage(&self) -> u128 {
        self.subnet_owner_percentage
    }
    fn subnet_delegate_stake_rewards_percentage(&self) -> u128 {
        self.subnet_delegate_stake_rewards_percentage
    }
}

pub trait VotingWeightPolicy {
    fn node_count_decay(&self) -> u128;
    fn stake_weight_power(&self) -> u128;
}

impl VotingWeightPolicy for AttestationPolicySnapshot {
    fn node_count_decay(&self) -> u128 {
        self.consensus_validator_node_count_decay
    }
    fn stake_weight_power(&self) -> u128 {
        self.consensus_validator_stake_weight_power
    }
}

impl VotingWeightPolicy for MatrixVotingParameters {
    fn node_count_decay(&self) -> u128 {
        self.validator_node_count_decay
    }
    fn stake_weight_power(&self) -> u128 {
        self.validator_stake_weight_power
    }
}

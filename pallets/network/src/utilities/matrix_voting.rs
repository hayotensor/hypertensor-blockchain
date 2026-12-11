//! Owner-controlled Matrix voting parameters, constrained by collective limits.
use crate::*;
use codec::{Decode, DecodeWithMemTracking, Encode};
use scale_info::TypeInfo;

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixVotingParameters {
    /// Q18 sibling-node weight decay; Q leaves allocated stake unchanged.
    pub validator_node_count_decay: u128,
    /// Q18 power applied to allocated voting stake; Q is linear, zero is equal weight.
    pub validator_stake_weight_power: u128,
}

impl Default for MatrixVotingParameters {
    fn default() -> Self {
        Self {
            validator_node_count_decay: PERCENTAGE_FACTOR_U128,
            validator_stake_weight_power: PERCENTAGE_FACTOR_U128,
        }
    }
}

impl MatrixVotingParameters {
    pub(crate) fn is_valid(&self) -> bool {
        self.validator_node_count_decay <= PERCENTAGE_FACTOR_U128
            && self.validator_stake_weight_power <= PERCENTAGE_FACTOR_U128
    }
}

/// Inclusive per-field limits. Equal endpoints fix a parameter to one value.
#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixVotingBounds {
    pub min: MatrixVotingParameters,
    pub max: MatrixVotingParameters,
}

impl Default for MatrixVotingBounds {
    fn default() -> Self {
        Self {
            min: MatrixVotingParameters {
                validator_node_count_decay: 0,
                validator_stake_weight_power: 0,
            },
            max: MatrixVotingParameters::default(),
        }
    }
}

impl MatrixVotingBounds {
    pub(crate) fn is_valid(&self) -> bool {
        self.min.is_valid()
            && self.max.is_valid()
            && self.min.validator_node_count_decay <= self.max.validator_node_count_decay
            && self.min.validator_stake_weight_power <= self.max.validator_stake_weight_power
    }

    pub(crate) fn contains(&self, value: &MatrixVotingParameters) -> bool {
        self.is_valid()
            && value.is_valid()
            && (self.min.validator_node_count_decay..=self.max.validator_node_count_decay)
                .contains(&value.validator_node_count_decay)
            && (self.min.validator_stake_weight_power..=self.max.validator_stake_weight_power)
                .contains(&value.validator_stake_weight_power)
    }

    /// Enforce tightened limits on old requests and defaults without scanning subnets.
    /// Invalid stored values or limits cannot open a round.
    pub(crate) fn clamp(&self, value: MatrixVotingParameters) -> Option<MatrixVotingParameters> {
        if !self.is_valid() || !value.is_valid() {
            return None;
        }
        Some(MatrixVotingParameters {
            validator_node_count_decay: value.validator_node_count_decay.clamp(
                self.min.validator_node_count_decay,
                self.max.validator_node_count_decay,
            ),
            validator_stake_weight_power: value.validator_stake_weight_power.clamp(
                self.min.validator_stake_weight_power,
                self.max.validator_stake_weight_power,
            ),
        })
    }
}

impl<T: Config> Pallet<T> {
    /// Effective voting parameters for future rounds; existing rounds retain their snapshot.
    pub fn matrix_voting_parameters(subnet_id: u32) -> Option<MatrixVotingParameters> {
        MatrixVotingLimits::<T>::get().clamp(SubnetMatrixVotingParameters::<T>::get(subnet_id))
    }
}

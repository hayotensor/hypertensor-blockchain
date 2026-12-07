//! Shared voting-weight arithmetic. Each mechanism supplies its own frozen parameters.
use crate::consensus::policy::VotingWeightPolicy;
use crate::*;

impl<T: Config> Pallet<T> {
    pub(crate) fn snapshot_consensus_voting_weights(
        subnet_id: u32,
        policy: &impl VotingWeightPolicy,
        validator_identity_ids: &BTreeMap<u32, u32>,
    ) -> ConsensusAttestorWeightSnapshot {
        let mut validator_nodes: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (subnet_node_id, validator_id) in validator_identity_ids {
            validator_nodes
                .entry(*validator_id)
                .or_default()
                .push(*subnet_node_id);
        }

        let mut weights = BTreeMap::new();
        // A snapshot can contain several u128 balances. Accumulate them at full width rather
        // than rejecting an election when their sum cannot be stored directly as a u128.
        // Node IDs are u32, so even the entire key space sums to less than 2^160.
        let mut total_weight = U256::zero();
        let node_count_decay = policy.node_count_decay();
        let percentage_factor = Self::percentage_factor_as_u128();
        let penalty_exponent = Self::get_percent_as_f64(
            percentage_factor.saturating_sub(node_count_decay.min(percentage_factor)),
        );

        for (validator_id, subnet_node_ids) in validator_nodes {
            let validator_delegate_stake = ValidatorDelegateStakeBalance::<T>::get(validator_id);
            let validator_node_weights = ValidatorNodeDelegateStakeWeights::<T>::get(validator_id);
            let snapshotted_node_count = subnet_node_ids.len() as u128;
            // The ownership map spans all subnets and is only needed when decay is enabled.
            let node_count = if node_count_decay < percentage_factor {
                ValidatorSubnetNodes::<T>::get(validator_id)
                    .get(&subnet_id)
                    .map(|subnet_nodes| subnet_nodes.len() as u128)
                    .unwrap_or(snapshotted_node_count)
                    .max(snapshotted_node_count)
            } else {
                snapshotted_node_count
            };
            // Compute only for the first positive allocation, then reuse across this validator's nodes.
            let mut decay_divisor = None;

            for subnet_node_id in subnet_node_ids {
                let allocation = validator_node_weights
                    .get(&(subnet_id, subnet_node_id))
                    .copied()
                    .unwrap_or(0)
                    .min(percentage_factor);
                let allocated_weight = Self::percent_mul(validator_delegate_stake, allocation);

                let node_weight = if allocated_weight > 0
                    && node_count > 1
                    && node_count_decay < percentage_factor
                {
                    let divisor = *decay_divisor
                        .get_or_insert_with(|| Self::pow(node_count as f64, penalty_exponent));

                    if divisor.is_finite() && divisor > 0.0 {
                        let decayed_weight = allocated_weight as f64 / divisor;
                        if decayed_weight.is_finite() && decayed_weight > 0.0 {
                            decayed_weight as u128
                        } else {
                            0
                        }
                    } else {
                        allocated_weight
                    }
                } else {
                    allocated_weight
                };

                total_weight += U256::from(node_weight);
                weights.insert(subnet_node_id, node_weight);
            }
        }

        let stake_weight_power = policy.stake_weight_power().min(percentage_factor);

        // Preserve representable raw weights exactly. If the aggregate exceeds u128, rescale
        // every weight by the same fraction using a full-width product. Rounding down ensures
        // that the stored sum fits and remains exactly the sum of the stored node weights.
        if stake_weight_power == percentage_factor || total_weight.is_zero() {
            let maximum = U256::from(u128::MAX);
            let total_weight = if total_weight > maximum {
                let mut normalized_total = 0u128;
                for node_weight in weights.values_mut() {
                    *node_weight = (U256::from(*node_weight) * maximum / total_weight).as_u128();
                    normalized_total += *node_weight;
                }
                normalized_total
            } else {
                total_weight.as_u128()
            };
            return ConsensusAttestorWeightSnapshot {
                weights,
                total_weight,
            };
        }

        let exponent = Self::get_percent_as_f64(stake_weight_power);
        let raw_total_weight = if total_weight <= U256::from(u128::MAX) {
            total_weight.as_u128() as f64
        } else {
            // Diminishing power can use raw totals wider than u128. At most 2^32 finite
            // u128 inputs also have a finite, positive f64 sum.
            weights.values().map(|weight| *weight as f64).sum()
        };
        let mut powered_total_weight = 0u128;

        for node_weight in weights.values_mut() {
            if *node_weight == 0 {
                continue;
            }

            let normalized_weight = *node_weight as f64 / raw_total_weight;
            let powered_weight =
                Self::get_f64_as_percentage(Self::pow(normalized_weight, exponent))
                    .min(percentage_factor);

            // Each transformed weight is at most Q18 and there are at most 2^32 node IDs,
            // so their aggregate fits in u128 without a fallible arithmetic branch.
            powered_total_weight += powered_weight;
            *node_weight = powered_weight;
        }

        ConsensusAttestorWeightSnapshot {
            weights,
            total_weight: powered_total_weight,
        }
    }
}

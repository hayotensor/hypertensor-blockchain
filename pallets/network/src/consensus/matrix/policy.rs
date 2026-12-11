//! Matrix policy reads current settings; open rounds retain this immutable snapshot.
use crate::*;
use frame_support::weights::Weight;

impl<T: Config> Pallet<T> {
    /// Bootstrap time cannot consume protection; newcomers are protected before eligibility too.
    pub(crate) fn matrix_node_is_immune(
        node_first_epoch: u32,
        subnet_first_epoch: u32,
        epoch: u32,
        immunity_epochs: u32,
    ) -> bool {
        u64::from(epoch)
            < u64::from(node_first_epoch.max(subnet_first_epoch)) + u64::from(immunity_epochs)
    }

    /// Additional configuration keys removed by every subnet-deletion path.
    pub(crate) fn matrix_configuration_cleanup_weight() -> Weight {
        T::DbWeight::get()
            .writes(2)
            .saturating_add(Weight::from_parts(0, 8_192))
    }

    pub fn matrix_policy_snapshot(subnet_id: u32) -> MatrixPolicySnapshot {
        MatrixPolicySnapshot {
            subnet_owner_percentage: SubnetOwnerPercentage::<T>::get(),
            subnet_delegate_stake_rewards_percentage:
                SubnetDelegateStakeRewardsPercentage::<T>::get(subnet_id),
            in_consensus_subnet_reputation_factor: InConsensusSubnetReputationFactor::<T>::get(),
            min_subnet_nodes: MinSubnetNodes::<T>::get(),
            node_immunity_epochs: SubnetMatrixNodeImmunityEpochs::<T>::get(subnet_id),
            min_subnet_node_reputation: MinSubnetNodeReputation::<T>::get(subnet_id),
            min_weight_decrease_reputation_threshold:
                SubnetNodeMinWeightDecreaseReputationThreshold::<T>::get(subnet_id),
            reputation_factors: SubnetMatrixServiceReputationFactors::<T>::get(subnet_id),
        }
    }

    pub fn do_owner_set_matrix_node_immunity_epochs(
        owner: T::AccountId,
        subnet_id: u32,
        value: u32,
    ) -> DispatchResult {
        ensure!(
            Self::is_subnet_owner(&owner, subnet_id).unwrap_or(false),
            Error::<T>::NotSubnetOwner
        );
        ensure!(
            Self::is_matrix_subnet(subnet_id),
            Error::<T>::InvalidConsensusMechanism
        );
        ensure!(
            value >= T::MinMatrixNodeImmunityEpochs::get()
                && value <= T::MaxMatrixNodeImmunityEpochs::get(),
            Error::<T>::InvalidMatrixNodeImmunityEpochs
        );
        SubnetMatrixNodeImmunityEpochs::<T>::insert(subnet_id, value);
        Self::deposit_event(Event::MatrixNodeImmunityEpochsUpdated {
            subnet_id,
            owner,
            value,
        });
        Ok(())
    }
}

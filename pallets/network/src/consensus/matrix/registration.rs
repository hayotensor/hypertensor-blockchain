//! Full active Matrix subnets replace one unprotected member during registration.
use super::*;

impl<T: Config> Pallet<T> {
    /// Charge a bounded scan and the existing maximum-owner removal envelope for active Matrix
    /// registrations. This also covers failing calls and the full metadata-cleanup-queue fallback.
    /// The scan allowance is conservative until a dedicated benchmark is calibrated.
    pub fn matrix_registration_replacement_weight(subnet_id: u32) -> Weight {
        let lookup = Self::subnet_lifecycle_read_weight();
        if !SubnetsData::<T>::get(subnet_id).is_some_and(|subnet| {
            subnet.state == SubnetState::Active
                && subnet.consensus_mechanism == ConsensusMechanism::Matrix
        }) {
            return lookup;
        }
        let n = u64::from(T::MaxMatrixSubnetNodesUpperBound::get());
        lookup
            // Frozen round/result decoding, at most n live membership reads and deterministic
            // (weight, ID) selection. Reserve separate proof space for both snapshots and nodes.
            .saturating_add(Weight::from_parts(5_000_000_000, 32_768 + 4_096 * n))
            .saturating_add(T::DbWeight::get().reads(n + 4))
            // Matrix has no election entries; the smallest election dimension overcharges it.
            .saturating_add(Self::admitted_subnet_node_removal_weight(
                T::MaxValidatorNodesUpperBound::get(),
                Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES,
            ))
            .saturating_add(Self::pending_node_removal_marker_clear_weight())
    }

    /// Called inside transactional registration, before caching any ownership maps or counters.
    /// Only recorded weights from the immediately preceding local epoch participate. In a valid
    /// NoScores result these are all zero; a missing/cancelled result cannot invent a ranking.
    pub(crate) fn remove_lowest_weight_matrix_node(
        subnet_id: u32,
        subnet: &SubnetData,
        epoch: u32,
    ) -> DispatchResult {
        let previous_epoch = epoch
            .checked_sub(1)
            .ok_or(Error::<T>::MatrixPreviousEpochWeightsUnavailable)?;
        let result = MatrixResults::<T>::get(subnet_id, previous_epoch)
            .ok_or(Error::<T>::MatrixPreviousEpochWeightsUnavailable)?;
        ensure!(
            result.outcome != MatrixOutcome::Cancelled
                && result.nodes.len() <= T::MaxMatrixSubnetNodesUpperBound::get() as usize,
            Error::<T>::MatrixPreviousEpochWeightsUnavailable
        );
        let first_subnet_epoch = subnet
            .consensus_eligible_from_subnet_epoch
            .ok_or(Error::<T>::MatrixPreviousEpochWeightsUnavailable)?;
        let round = MatrixRounds::<T>::get(subnet_id, epoch);
        let immunity_epochs = round
            .as_ref()
            .map(|round| round.policy.node_immunity_epochs)
            .unwrap_or_else(|| SubnetMatrixNodeImmunityEpochs::<T>::get(subnet_id));
        let candidate = result
            .nodes
            .iter()
            .filter_map(|(&id, metrics)| {
                let node = SubnetNodesData::<T>::try_get(subnet_id, id).ok()?;
                // Honor the current round's frozen protection even after an owner update.
                // Nodes outside that roster use the same duration and eligibility-based clock.
                let immune = round
                    .as_ref()
                    .filter(|round| round.node(id).is_some())
                    .map(|round| round.immune_nodes.contains(&id))
                    .unwrap_or_else(|| {
                        Self::matrix_node_is_immune(
                            node.classification.start_epoch,
                            first_subnet_epoch,
                            epoch,
                            immunity_epochs,
                        )
                    });
                (!immune).then_some((metrics.weight, id))
            })
            .min()
            .map(|(_, id)| id)
            .ok_or(Error::<T>::NoMatrixNodeEligibleForReplacement)?;
        ensure!(
            Self::remove_admitted_subnet_node(subnet_id, candidate)?,
            Error::<T>::NoMatrixNodeEligibleForReplacement
        );
        Ok(())
    }
}

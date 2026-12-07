//! Attestation slot admission, settlement and proposer election.
//! Matrix never uses these weight reservations.
use crate::*;
use frame_support::weights::{Weight, WeightMeter};

impl<T: Config> Pallet<T> {
    /// Attestation-only admission for settlement, recovery, and proposer election.
    ///
    /// Settlement uses the bounded historical and physical queue sizes. Election reserves every
    /// admitted node because settlement can promote Probation candidates, but cannot admit new
    /// nodes. Optional maintenance never borrows from this envelope.
    pub(crate) fn attestation_slot_weight(
        historical_items: u32,
        queued_nodes: u32,
        admitted_nodes: u32,
    ) -> Weight {
        Self::attestation_slot_weight_reservation(historical_items, queued_nodes, admitted_nodes).0
    }

    /// Return the complete admission and the part attributable solely to reward-failure
    /// persistence. Taking the branch maximum before subtraction keeps rejected/cancelled
    /// settlement, slash reservations and every non-queue proof covered after a refund.
    fn attestation_slot_weight_reservation(
        historical_items: u32,
        queued_nodes: u32,
        admitted_nodes: u32,
    ) -> (Weight, Weight) {
        let historical_items = historical_items.min(T::MaxSubnetNodesUpperBound::get());
        let h = historical_items.max(Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES);
        let q = queued_nodes
            .min(T::MaxRegisteredNodesUpperBound::get())
            .max(1);
        let e = admitted_nodes
            .min(T::MaxSubnetNodesUpperBound::get())
            .max(Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES);
        let minimum_identity_attestors = Self::min_identity_attestors_for_ratio(
            Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES,
            T::SuperMajorityAttestationRatio::get(),
        );
        let max_non_attestors = h.saturating_sub(minimum_identity_attestors);
        let non_attestor_reputation = if max_non_attestors == 0 {
            Weight::zero()
        } else {
            T::WeightInfo::emission_step_accepted_non_attestor_reputation(max_non_attestors)
        };
        let accepted = T::WeightInfo::emission_step(h)
            .saturating_add(
                T::WeightInfo::emission_step_accepted_queue_mutations(q).max(
                    T::WeightInfo::emission_step_accepted_queue_mutations_front(q),
                ),
            )
            .saturating_add(T::WeightInfo::emission_step_accepted_below_min_weight_reputation(h))
            .saturating_add(
                T::WeightInfo::consensus_node_reward_snapshot().saturating_mul(u64::from(h)),
            )
            .saturating_add(non_attestor_reputation);
        let pending_slash = T::WeightInfo::pending_node_slash_lock_read()
            .saturating_add(T::WeightInfo::pending_node_slash_reservation_update())
            .saturating_add(T::WeightInfo::pending_consensus_operation_enqueue());
        let rejected = T::WeightInfo::emission_step_rejected(h).saturating_add(pending_slash);
        let cancelled = T::WeightInfo::emission_step_cancelled();
        let (settlement_branch, refundable) = if historical_items == 0 {
            (
                T::WeightInfo::emission_step_missing()
                    .saturating_add(pending_slash)
                    .max(cancelled),
                Weight::zero(),
            )
        } else {
            let without_enqueue = accepted.max(rejected).max(cancelled);
            let with_enqueue = accepted
                .saturating_add(Self::consensus_operations_enqueue_weight(
                    h.saturating_add(3),
                ))
                .max(rejected)
                .max(cancelled);
            (with_enqueue, with_enqueue.saturating_sub(without_enqueue))
        };
        let settlement = settlement_branch
            .saturating_add(T::WeightInfo::consensus_settlement_recovery())
            .saturating_add(T::DbWeight::get().reads_writes(3, 3))
            .saturating_add(Self::pending_subnet_node_removal_proof_weight());
        (
            settlement
                .saturating_add(Self::attestation_election_weight(e))
                // Settlement, precheck, rewards and slash guards. The common dispatcher
                // reserves the mechanism selector before entering this handler.
                .saturating_add(Self::subnet_lifecycle_read_weight().saturating_mul(5)),
            refundable,
        )
    }

    /// Bound Attestation election including mechanism-specific policy selection.
    pub(crate) fn attestation_election_weight(nodes: u32) -> Weight {
        // Existing benchmark plus the mechanism guard. The Attestation policy
        // reader already knows its mechanism and does not re-read it for voting settings.
        T::WeightInfo::elect_validator(nodes)
            .saturating_add(Self::subnet_lifecycle_read_weight())
    }

    /// The caller pays the generated fixed selector envelope before these bounded reads.
    fn select_attestation_slot_weight(subnet_id: u32, subnet_epoch: u32) -> (Weight, Weight) {
        let historical_items = subnet_epoch
            .checked_sub(1)
            .map(|epoch| SubnetConsensusSubmissionMaxItems::<T>::get(subnet_id, epoch))
            .unwrap_or(0);
        let admitted_nodes = TotalAdmittedSubnetNodes::<T>::get(subnet_id);
        let queued_nodes = TotalSubnetNodes::<T>::get(subnet_id).saturating_sub(admitted_nodes);
        Self::attestation_slot_weight_reservation(historical_items, queued_nodes, admitted_nodes)
    }

    /// Check Attestation's complete mandatory path independently of Matrix.
    pub(crate) fn attestation_mandatory_hook_weight() -> Weight {
        Self::subnet_slot_hook_base_weight()
            .saturating_add(T::WeightInfo::emission_step_selectors())
            .saturating_add(
                Self::attestation_slot_weight(
                    T::MaxSubnetNodesUpperBound::get(),
                    T::MaxRegisteredNodesUpperBound::get(),
                    T::MaxSubnetNodesUpperBound::get(),
                )
                .max(Self::attestation_slot_weight(
                    0,
                    0,
                    T::MaxSubnetNodesUpperBound::get(),
                )),
            )
    }

    /// Called only after the common dispatcher has selected an Attestation subnet.
    /// Admit settlement and the next election together before either can mutate state.
    pub(crate) fn run_attestation_subnet_slot(
        meter: &mut WeightMeter,
        epoch: u32,
        subnet_id: u32,
    ) -> Option<Weight> {
        if meter
            .try_consume(T::WeightInfo::emission_step_selectors())
            .is_err()
        {
            return None;
        }
        let (mandatory, refundable) = Self::select_attestation_slot_weight(subnet_id, epoch);
        if meter.try_consume(mandatory).is_err() {
            return None;
        }
        let enqueued = Self::attestation_settlement_step(&mut WeightMeter::new(), epoch, subnet_id);
        // Election freezes an AttestationPolicySnapshot after settling the old round.
        Self::attestation_election_prepaid(subnet_id, epoch);
        Some(refundable.saturating_sub(enqueued))
    }

    /// A direct opening request pays only for Attestation's count selector and election.
    pub(crate) fn run_attestation_election(
        meter: &mut WeightMeter,
        epoch: u32,
        subnet_id: u32,
    ) -> bool {
        let selector = T::DbWeight::get()
            .reads(1)
            .saturating_add(Weight::from_parts(0, 4_096));
        if meter.try_consume(selector).is_err() {
            return false;
        }
        let nodes = TotalAdmittedSubnetNodes::<T>::get(subnet_id)
            .min(T::MaxSubnetNodesUpperBound::get())
            .max(Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES);
        let mandatory = Self::attestation_election_weight(nodes)
            .saturating_add(Self::subnet_lifecycle_read_weight());
        if meter.try_consume(mandatory).is_err() {
            return false;
        }
        Self::attestation_election_prepaid(subnet_id, epoch);
        true
    }

    fn attestation_election_prepaid(subnet_id: u32, epoch: u32) {
        if let Some(subnet) = SubnetsData::<T>::get(subnet_id) {
            if subnet.state == SubnetState::Active
                && Self::_is_subnet_active_and_live(&subnet, epoch)
            {
                Self::elect_validator(subnet_id, epoch);
            }
        }
    }

    /// Settle the prior subnet epoch under a reward-core envelope that is independent from
    /// election, physical cleanup, registration, and burn maintenance.
    pub fn attestation_settlement_step(
        weight_meter: &mut WeightMeter,
        current_subnet_epoch: u32,
        subnet_id: u32,
    ) -> Weight {
        let selector = Self::subnet_lifecycle_read_weight();
        if weight_meter.try_consume(selector).is_err() {
            return Weight::zero();
        }
        if !Self::subnet_uses_consensus(subnet_id, ConsensusMechanism::Attestation) {
            return Weight::zero();
        }
        let db_weight = T::DbWeight::get();

        // We know the subnet exists because to call this function `SlotAssignment` must exist
        // for the given subnet_id called in `on_initialize` on this block step.

        // Each slot processes only its preceding epoch. Old unfinished rounds never become a
        // retry backlog and cannot hold up election of the current round.
        let Some(settlement_subnet_epoch) = current_subnet_epoch.checked_sub(1) else {
            return Weight::zero();
        };

        let historical_items =
            SubnetConsensusSubmissionMaxItems::<T>::get(subnet_id, settlement_subnet_epoch)
                .min(T::MaxSubnetNodesUpperBound::get());
        weight_meter.consume(db_weight.reads(1));
        let precheck_weight = if historical_items == 0 {
            T::WeightInfo::precheck_subnet_consensus_submission_missing()
        } else {
            T::WeightInfo::precheck_subnet_consensus_submission(historical_items)
        }
        .max(T::WeightInfo::precheck_subnet_consensus_submission_cancelled())
        .saturating_add(T::WeightInfo::consensus_settlement_recovery())
        .saturating_add(Self::subnet_lifecycle_read_weight());

        if !weight_meter.can_consume(precheck_weight) {
            return Weight::zero();
        }

        // Missing proposals can be economically settled even when the emission allocation was
        // omitted. Submitted rounds use the same definitive-zero rule below once the earlier
        // global allocation slot has passed.
        let (consensus_submission_data, _) =
            Self::precheck_subnet_consensus_submission(subnet_id, settlement_subnet_epoch);
        weight_meter.consume(precheck_weight);
        let Some(mut consensus_submission_data) = consensus_submission_data else {
            // Every admitted old round must terminate. This also covers future precheck exits
            // without turning unusable evidence into an absence penalty.
            // Cancellation is covered by the recovery envelope reserved in precheck_weight.
            Self::cancel_consensus_round(subnet_id, settlement_subnet_epoch);
            return Weight::zero();
        };

        weight_meter.consume(db_weight.reads(1));
        // The global allocation slot precedes every subnet settlement slot. Consequently, by the
        // time this code runs, either a missing epoch record or an omitted subnet key definitively
        // means zero allocation; settlement still finishes normally. Explicit empty
        // records are still written by `handle_subnet_emission_weights` to make this state visible.
        let (subnets_emissions, subnet_weight, has_reward_allocation) =
            match FinalSubnetEmissionWeights::<T>::try_get(current_subnet_epoch) {
                Ok(subnet_emission_weights) => {
                    match subnet_emission_weights.subnet_weights.get(&subnet_id) {
                        Some(weight) => {
                            let emissions = subnet_emission_weights.subnets_emissions;
                            (emissions, *weight, emissions != 0 && *weight != 0)
                        }
                        None => (0, 0, false),
                    }
                }
                Err(()) => (0, 0, false),
            };

        if !has_reward_allocation {
            // The proposer base reward is a separate stake credit and is not derived from
            // `RewardsData`. Preserve the historical no-allocation semantics by suppressing that
            // credit too; quorum, slash, reputation, and finalization still run.
            consensus_submission_data.policy.base_validator_reward = 0;
        }

        let (rewards_data, rewards_block_weight) = Self::calculate_rewards_with_policy(
            subnets_emissions,
            subnet_weight,
            &consensus_submission_data.policy,
        );
        weight_meter.consume(rewards_block_weight);
        let enqueue_weight = Self::distribute_rewards_for_round(
            weight_meter,
            subnet_id,
            current_subnet_epoch,
            settlement_subnet_epoch,
            consensus_submission_data,
            rewards_data,
        );
        // If reward preparation could not complete, give this round a terminal cancellation.
        // Its work was reserved in precheck_weight. Election is independent of this outcome.
        Self::cancel_consensus_round(subnet_id, settlement_subnet_epoch);
        enqueue_weight
    }
}

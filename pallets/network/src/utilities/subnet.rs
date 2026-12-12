// Copyright (C) Hypertensor.
// SPDX-License-Identifier: Apache-2.0

// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// 	http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::*;
use frame_support::pallet_prelude::DispatchError;
use frame_support::weights::Weight;

impl<T: Config> Pallet<T> {
    pub(crate) fn consensus_node_capacity(mechanism: ConsensusMechanism) -> u32 {
        match mechanism {
            ConsensusMechanism::Attestation => MaxAttestationSubnetNodes::<T>::get(),
            ConsensusMechanism::Matrix => MaxMatrixSubnetNodes::<T>::get(),
        }
    }

    pub(crate) fn subnet_node_capacity(subnet_id: u32) -> u32 {
        SubnetsData::<T>::get(subnet_id)
            .map(|subnet| Self::consensus_node_capacity(subnet.consensus_mechanism))
            .unwrap_or(0)
    }

    /// Mechanism/lifecycle lookup plus admitted-population and capacity storage reads.
    pub(crate) fn admission_capacity_read_weight() -> Weight {
        Self::subnet_lifecycle_read_weight()
            .saturating_add(T::DbWeight::get().reads(2))
            .saturating_add(Weight::from_parts(0, 8_192))
    }

    pub(crate) fn ensure_consensus_mechanism_supported(
        mechanism: ConsensusMechanism,
    ) -> DispatchResult {
        if mechanism == ConsensusMechanism::Matrix {
            ensure!(
                T::EpochLength::get() >= 2,
                Error::<T>::InvalidMatrixEpochLength
            );
        }
        ensure!(
            MinSubnetNodes::<T>::get() <= Self::consensus_node_capacity(mechanism),
            Error::<T>::MaxSubnetNodes
        );
        Ok(())
    }

    pub fn get_available_subnet_slot() -> Result<u32, DispatchError> {
        let epoch_length = T::EpochLength::get();
        // Network-wide hook work owns the leading designated slots; subnet work may only use the
        // remaining schedule. See the named `NETWORK_*_SLOT` constants and `on_initialize`.
        // Saturation makes an invalid runtime configuration fail closed with
        // `NoAvailableSlots` instead of underflowing while calculating capacity.
        let max_slots = epoch_length.saturating_sub(T::DesignatedEpochSlots::get());

        // Get currently assigned slots
        let assigned_slots = AssignedSlots::<T>::get();

        ensure!(
            (assigned_slots.len() as u32) < max_slots,
            Error::<T>::NoAvailableSlots
        );

        // Find the first free subnet-specific slot after the network-wide hook schedule.
        let free_slot = (T::DesignatedEpochSlots::get()..epoch_length)
            .find(|slot| !assigned_slots.contains(slot))
            .ok_or(Error::<T>::NoAvailableSlots)?;

        Ok(free_slot)
    }

    pub(crate) fn insert_subnet_slot_assignment(subnet_id: u32, free_slot: u32) {
        let mut assigned_slots = AssignedSlots::<T>::get();

        // Update assigned slots set
        assigned_slots.insert(free_slot);
        AssignedSlots::<T>::put(assigned_slots);

        // Assign
        SubnetSlot::<T>::insert(subnet_id, free_slot);
        SlotAssignment::<T>::insert(free_slot, subnet_id);
    }

    /// Remove a subnet from its slot
    pub fn free_slot_of_subnet(subnet_id: u32) {
        let assigned_slots = AssignedSlots::<T>::get();

        if let Some(slot) = SubnetSlot::<T>::take(subnet_id) {
            SlotAssignment::<T>::remove(slot);

            let mut assigned_slots = assigned_slots;
            assigned_slots.remove(&slot);
            AssignedSlots::<T>::put(assigned_slots);
        }
    }

    pub fn get_target_subnet_nodes(min_subnet_nodes: u32) -> u32 {
        min_subnet_nodes
    }

    // Check if the subnet state is registered, and if it's in the registration period
    pub fn is_subnet_registering(subnet_id: u32, state: SubnetState, epoch: u32) -> bool {
        // Only Registered state can be in registration period
        if state != SubnetState::Registered {
            return false;
        }

        if let Ok(registered_epoch) = SubnetRegistrationEpoch::<T>::try_get(subnet_id) {
            let max_registration_epoch =
                registered_epoch.saturating_add(SubnetRegistrationEpochs::<T>::get());
            epoch <= max_registration_epoch
        } else {
            false
        }
    }

    // Check if the subnet state is registered, and if it's in the enactment period
    pub fn is_subnet_in_enactment(subnet_id: u32, state: SubnetState, epoch: u32) -> bool {
        // Only Registered subnets can be in enactment period
        if state != SubnetState::Registered {
            return false;
        }

        if let Ok(registered_epoch) = SubnetRegistrationEpoch::<T>::try_get(subnet_id) {
            let max_registration_epoch =
                registered_epoch.saturating_add(SubnetRegistrationEpochs::<T>::get());
            let max_enactment_epoch =
                max_registration_epoch.saturating_add(SubnetEnactmentEpochs::<T>::get());

            // Must be past registration but within enactment
            epoch > max_registration_epoch && epoch <= max_enactment_epoch
        } else {
            false
        }
    }

    pub(crate) fn ensure_subnet_exists(subnet_id: u32) -> DispatchResult {
        ensure!(Self::subnet_exists(subnet_id), Error::<T>::InvalidSubnetId);
        Ok(())
    }

    pub fn subnet_exists(subnet_id: u32) -> bool {
        SubnetsData::<T>::contains_key(subnet_id)
    }

    pub fn is_subnet_registered(subnet_id: u32) -> Option<bool> {
        match SubnetsData::<T>::try_get(subnet_id) {
            Ok(subnet) => Some(subnet.state == SubnetState::Registered),
            Err(()) => None,
        }
    }

    pub fn is_subnet_active(subnet_id: u32) -> Option<bool> {
        match SubnetsData::<T>::try_get(subnet_id) {
            Ok(subnet) => Some(subnet.state == SubnetState::Active),
            Err(()) => None,
        }
    }

    pub fn is_subnet_active_and_live(subnet_id: u32, subnet_epoch: u32) -> Option<bool> {
        match SubnetsData::<T>::try_get(subnet_id) {
            Ok(subnet) => Some(Self::_is_subnet_active_and_live(&subnet, subnet_epoch)),
            Err(()) => None,
        }
    }

    pub fn _is_subnet_active_and_live(subnet: &SubnetData, subnet_epoch: u32) -> bool {
        subnet.state == SubnetState::Active
            && subnet
                .consensus_eligible_from_subnet_epoch
                .is_some_and(|eligible_from_epoch| eligible_from_epoch <= subnet_epoch)
    }

    pub fn is_subnet_owner(account_id: &T::AccountId, subnet_id: u32) -> Option<bool> {
        match SubnetOwner::<T>::try_get(subnet_id) {
            Ok(owner) => Some(&owner == account_id),
            Err(()) => None,
        }
    }

    pub fn get_current_registration_cost(block: u32) -> u128 {
        let last_registration_cost = LastRegistrationCost::<T>::get();
        let min_price = MinRegistrationCost::<T>::get();
        let last_updated = LastSubnetRegistrationBlock::<T>::get();
        let decay_blocks = RegistrationCostDecayBlocks::<T>::get();
        let alpha = RegistrationCostAlpha::<T>::get();

        let delta_blocks = block.saturating_sub(last_updated);

        // Already at min or no decay period
        if decay_blocks == 0 || last_registration_cost <= min_price {
            return last_registration_cost.max(min_price);
        }

        // Fully decayed: exactly min price
        if delta_blocks >= decay_blocks {
            return min_price;
        }

        let diff = last_registration_cost.saturating_sub(min_price);

        let remaining_frac = Self::percent_div(
            (decay_blocks.saturating_sub(delta_blocks)) as u128,
            decay_blocks as u128,
        );

        // Apply concave exponential: exponent α < 1
        // e.g., α = 0.5 = sqrt (concave)
        // concave factor = remaining_frac ^ alpha
        let concave_factor = Self::pow(
            Self::get_percent_as_f64(remaining_frac),
            Self::get_percent_as_f64(alpha),
        );

        let safe_diff_f64 = (diff as f64).min(u128::MAX as f64 / concave_factor); // prevent inf
        let addend = (safe_diff_f64 * concave_factor).clamp(0.0, u128::MAX as f64) as u128;

        let decayed = min_price.saturating_add(addend);

        decayed.min(u128::MAX).max(min_price)
    }

    pub fn update_last_registration_cost(current_cost: u128, block: u32) {
        let new_cost = Self::percent_mul(current_cost, NewRegistrationCostMultiplier::<T>::get());
        LastRegistrationCost::<T>::put(new_cost);
        LastSubnetRegistrationBlock::<T>::put(block);
    }

    /// Update bootnode set
    ///
    /// Allows accessible (set by owner) to set the official bootnodes
    ///
    /// These are used for new nodes and overwatch nodes
    ///
    /// * Note: Each subnet node can have a bootnode and Overwatchers will check those as well
    ///
    /// subnet_id: Subnet ID of bootnode set
    /// add: Bootnodes to add to set {peer_id, multiaddr}
    /// remove: Bootnodes to remove from set {peer_id}
    pub fn do_update_bootnodes(
        origin: T::RuntimeOrigin,
        subnet_id: u32,
        add: BTreeMap<PeerId, NetworkBytes<T>>,
        remove: BTreeSet<PeerId>,
    ) -> DispatchResult {
        let account_id: T::AccountId = ensure_signed(origin)?;

        ensure!(
            SubnetsData::<T>::contains_key(subnet_id),
            Error::<T>::InvalidSubnetId
        );

        // Must be owner or have access
        // The owner has the ability to set access so instead of requiring them to add to the list, we allow them to be the caller
        ensure!(
            Self::is_subnet_owner(&account_id, subnet_id).unwrap_or(false)
                || SubnetBootnodeAccess::<T>::get(subnet_id).contains(&account_id),
            Error::<T>::InvalidAccess
        );

        let max_bootnodes = MaxBootnodes::<T>::get();

        SubnetBootnodes::<T>::try_mutate(subnet_id, |bootnodes| -> DispatchResult {
            for item in remove.iter() {
                Self::ensure_bootnode_peer_id_bounded(item)?;
                bootnodes.remove(item);
            }

            for (peer_id, multiaddr) in add.iter() {
                Self::ensure_bootnode_bounded(peer_id, multiaddr)?;

                // Verify new bootnode
                let addr: &[u8] = &multiaddr.clone();

                ensure!(
                    multiaddr::verify(addr).is_ok(),
                    Error::<T>::InvalidMultiaddr
                );

                bootnodes.insert(peer_id.clone(), multiaddr.clone());
            }

            ensure!(
                bootnodes.len() <= max_bootnodes as usize,
                Error::<T>::TooManyBootnodes
            );

            Ok(())
        })?;

        Self::deposit_event(Event::BootnodesUpdated {
            subnet_id,
            added: add,
            removed: remove,
        });

        Ok(())
    }

    pub fn ensure_subnet_registration_metadata_bounded(
        subnet_registration_data: &RegistrationSubnetData<T>,
    ) -> DispatchResult {
        Self::ensure_subnet_name_bounded(&subnet_registration_data.name)?;
        Self::ensure_subnet_repo_bounded(&subnet_registration_data.repo)?;
        Self::ensure_subnet_description_bounded(&subnet_registration_data.description)?;
        Self::ensure_subnet_misc_bounded(&subnet_registration_data.misc)?;
        // Check the caller-controlled map cardinality before any later path iterates its values.
        // The stored whitelist and `InitialValidatorData` are removed as whole values, so their
        // proof size must remain within the same compile-time domain used by removal benchmarks.
        ensure!(
            subnet_registration_data.initial_validators.len()
                <= T::MaxRegisteredNodesUpperBound::get() as usize,
            Error::<T>::InvalidSubnetRegistrationInitialColdkeys
        );
        Self::ensure_bootnodes_bounded(&subnet_registration_data.bootnodes)
    }

    pub fn ensure_subnet_name_bounded(value: &[u8]) -> DispatchResult {
        ensure!(
            value.len() <= T::MaxVectorLength::get() as usize,
            Error::<T>::SubnetNameTooLong
        );
        Ok(())
    }

    pub fn ensure_subnet_repo_bounded(value: &[u8]) -> DispatchResult {
        ensure!(
            value.len() <= T::MaxUrlLength::get() as usize,
            Error::<T>::SubnetRepoTooLong
        );
        Ok(())
    }

    pub fn ensure_subnet_description_bounded(value: &[u8]) -> DispatchResult {
        ensure!(
            value.len() <= T::MaxVectorLength::get() as usize,
            Error::<T>::SubnetDescriptionTooLong
        );
        Ok(())
    }

    pub fn ensure_subnet_misc_bounded(value: &[u8]) -> DispatchResult {
        ensure!(
            value.len() <= T::MaxVectorLength::get() as usize,
            Error::<T>::SubnetMiscTooLong
        );
        Ok(())
    }

    pub fn ensure_bootnodes_bounded(
        bootnodes: &BTreeMap<PeerId, NetworkBytes<T>>,
    ) -> DispatchResult {
        for (peer_id, multiaddr) in bootnodes.iter() {
            Self::ensure_bootnode_bounded(peer_id, multiaddr)?;
        }
        Ok(())
    }

    pub fn ensure_bootnode_bounded(
        peer_id: &PeerId,
        multiaddr: &NetworkBytes<T>,
    ) -> DispatchResult {
        Self::ensure_bootnode_peer_id_bounded(peer_id)?;
        ensure!(
            multiaddr.len() <= T::MaxUrlLength::get() as usize,
            Error::<T>::SubnetBootnodeTooLong
        );
        Ok(())
    }

    pub fn ensure_bootnode_peer_id_bounded(peer_id: &PeerId) -> DispatchResult {
        ensure!(
            peer_id.0.len() <= T::MaxVectorLength::get() as usize,
            Error::<T>::InvalidBootnodePeerId
        );
        ensure!(
            Self::validate_peer_id(peer_id),
            Error::<T>::InvalidBootnodePeerId
        );
        Ok(())
    }

    pub fn can_subnet_be_active(subnet_id: u32) -> (bool, Option<SubnetRemovalReason>) {
        let Some(subnet) = SubnetsData::<T>::get(subnet_id) else {
            return (false, None);
        };
        if SubnetReputation::<T>::get(subnet_id) < MinSubnetReputation::<T>::get() {
            return (false, Some(SubnetRemovalReason::MinReputation));
        }

        // Both consensus mechanisms use the same admitted-node minimum.
        let minimum_nodes = MinSubnetNodes::<T>::get();
        // Matrix has no electable-node count; admitted membership is authoritative.
        if TotalAdmittedSubnetNodes::<T>::get(subnet_id) < minimum_nodes {
            return (false, Some(SubnetRemovalReason::MinSubnetNodes));
        }

        if subnet.consensus_mechanism == ConsensusMechanism::Attestation {
            let mut identities = BTreeSet::new();
            for node in Self::effective_consensus_validator_ids(subnet_id)
                .into_iter()
                .take(T::MaxSubnetNodesUpperBound::get() as usize)
            {
                if let Some(validator) = SubnetNodeValidatorId::<T>::get(subnet_id, node) {
                    identities.insert(validator);
                }
                if identities.len() >= Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES as usize {
                    break;
                }
            }
            if !Self::has_minimum_consensus_validator_identity_set(identities.len() as u32) {
                return (false, Some(SubnetRemovalReason::MinValidatorIdentities));
            }
        }

        let subnet_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<T>::get(subnet_id);
        let min_subnet_delegate_stake_balance = MinSubnetDelegateStakeBalance::<T>::get();

        if subnet_delegate_stake_balance < min_subnet_delegate_stake_balance {
            return (false, Some(SubnetRemovalReason::MinSubnetDelegateStake));
        }

        (true, None)
    }

    pub fn get_friendly_subnet_id(subnet_id: u32) -> Option<u32> {
        if let Some(subnet_id) = SubnetIdFriendlyUid::<T>::get(subnet_id) {
            Some(subnet_id)
        } else {
            None
        }
    }

    /// Gate subnet registration behind the current subnet registration policy.
    pub fn ensure_subnet_registration_allowed(
        coldkey: &T::AccountId,
        subnet_id: u32,
    ) -> DispatchResult {
        if !RequireSubnetRegistrationWhitelist::<T>::get() {
            return Ok(());
        }
        ensure!(
            SubnetRegistrationWhitelist::<T>::get(coldkey, subnet_id),
            Error::<T>::ColdkeyRegistrationWhitelist
        );

        Ok(())
    }
}

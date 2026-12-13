use super::mock::*;
use super::test_utils::*;
use crate::Event;
use crate::{
    AttestorMinRewardFactor, AttestorRewardExponent, BaseNodeBurnAmount, BaseSlashPercentage,
    BaseValidatorReward, ConsensusValidatorIdentityAttestationPercentage,
    ConsensusValidatorNodeCountDecayUpdateInterval,
    ConsensusValidatorStakeWeightPowerUpdateInterval, DefaultOverwatchSubnetWeight,
    DelegateStakeCooldownEpochs, DelegateStakeSubnetRemovalInterval, DelegateStakeWeightFactor,
    Error, InConsensusSubnetReputationFactor, LessThanMinNodesSubnetReputationFactor,
    MaxAttestationSubnetNodes, MaxBootnodes, MaxChurnLimit, MaxChurnLimitMultiplier,
    MaxConsensusValidatorStakeWeightPower, MaxDelegateStakePercentage, MaxMatrixSubnetNodes,
    MaxMaxRegisteredNodes, MaxMinSubnetNodeReputation, MaxNodeBurnRate, MaxNodeReputationFactor,
    MaxOverwatchNodes, MaxProbationRounds, MaxQueueEpochs, MaxRewardRateDecrease, MaxSlashAmount,
    MaxSubnetBootnodeAccess, MaxSubnetDelegateStakeRewardsPercentageChange, MaxSubnetMinStake,
    MaxSubnetNodeMinWeightDecreaseReputationThreshold, MaxSubnets, MaxSwapQueueCallsPerBlock,
    MaxUnbondings, MinActiveNodeStakeEpochs, MinChurnLimit, MinChurnLimitMultiplier,
    MinConsensusValidatorStakeWeightPower, MinDelegateStakeDeposit, MinDelegateStakePercentage,
    MinMaxRegisteredNodes, MinMinSubnetNodeReputation, MinNodeBurnRate, MinNodeReputationFactor,
    MinProbationRounds, MinQueueEpochs, MinRegistrationCost, MinSubnetDelegateStakeBalance,
    MinSubnetMinStake, MinSubnetNodes, MinSubnetRegistrationEpochs, MinSubnetReputation,
    NetworkMaxStakeBalance, NetworkPauseStartBlock, NewRegistrationCostMultiplier,
    NodeDelegateStakeCooldownEpochs, NodeRewardRateUpdatePeriod,
    NotInConsensusSubnetReputationFactor, OverwatchCommitCutoffPercent,
    OverwatchEpochLengthMultiplier, OverwatchEpochStartBlock, OverwatchMinStakeBalance,
    OverwatchStakeWeightFactor, OverwatchValidatorWhitelist, OverwatchWeightFactor,
    RegistrationCostAlpha, RegistrationCostDecayBlocks, RequireSubnetRegistrationWhitelist,
    StakeCooldownEpochs, StrongRejectionThreshold, SubnetDelegateStakeRewardsUpdatePeriod,
    SubnetDistributionPower, SubnetEnactmentEpochs, SubnetName, SubnetNodeValidatorId,
    SubnetOwnerPercentage, SubnetRegistrationEpochs, SubnetRegistrationWhitelist,
    SubnetRemovalActivationCooldown, SubnetRemovalCheckInterval, SubnetWeightFactors,
    SubnetWeightFactorsData, SubnetsData, TotalValidatorNodes, TxRateLimit,
    ValidatorAbsentSubnetReputationFactor, ValidatorNodeDelegateStakeWeightUpdateInterval,
    ValidatorNodeDelegateStakeWeights, ValidatorRewardK, ValidatorRewardMidpoint,
    ValidatorSubnetNodes,
};
use frame_support::{assert_err, assert_noop, assert_ok};

//
// Admin / Collective Extrinsic Tests
//

#[test]
fn test_network_bound_config_values() {
    new_test_ext().execute_with(|| {
        assert_eq!(<Test as crate::Config>::MaxVectorLength::get(), 1024);
        assert_eq!(<Test as crate::Config>::MaxUrlLength::get(), 1024);
        assert_eq!(<Test as crate::Config>::MaxSocialIdLength::get(), 255);
        assert_eq!(<Test as crate::Config>::ValidatorArgsLimit::get(), 4096);
        assert_eq!(<Test as crate::Config>::MaxSwapQueueLength::get(), 1000);
        assert_eq!(
            <Test as crate::Config>::MinAttestationPercentage::get(),
            test_percent(2, 3)
        );
        assert_eq!(
            <Test as crate::Config>::SuperMajorityAttestationRatio::get(),
            test_percent(7, 8)
        );
        assert_eq!(<Test as crate::Config>::InitialSubnetUid::get(), 128_000);
        assert_eq!(
            crate::TotalSubnetUids::<Test>::get(),
            <Test as crate::Config>::InitialSubnetUid::get()
        );
        assert_eq!(
            <Test as crate::Config>::MaxSubnetNodesUpperBound::get(),
            512
        );
        assert_eq!(<Test as crate::Config>::MaxBootnodesUpperBound::get(), 256);
        assert_eq!(
            <Test as crate::Config>::MaxSubnetBootnodeAccessUpperBound::get(),
            256
        );
        assert_eq!(<Test as crate::Config>::MaxChurnLimitUpperBound::get(), 64);
        assert_eq!(
            <Test as crate::Config>::MaxOverwatchCommitCutoffPercent::get(),
            test_percent(19, 20)
        );
        assert_eq!(
            <Test as crate::Config>::MaxRegisteredNodesUpperBound::get(),
            64
        );
        assert_eq!(<Test as crate::Config>::MaxUnbondingsUpperBound::get(), 256);
        assert_eq!(
            <Test as crate::Config>::MaxSwapCallsPerBlockUpperBound::get(),
            1_000
        );
    });
}

#[test]
fn collective_capacity_limits_cannot_exceed_runtime_ceilings() {
    new_test_ext().execute_with(|| {
        let origin = || RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5));

        assert_err!(
            Network::set_max_bootnodes(
                origin(),
                <Test as crate::Config>::MaxBootnodesUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidMaxBootnodes
        );
        assert_err!(
            Network::set_max_subnet_bootnodes_access(
                origin(),
                <Test as crate::Config>::MaxSubnetBootnodeAccessUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidMaxSubnetBootnodeAccess
        );
        assert_err!(
            Network::set_churn_limits(
                origin(),
                1,
                <Test as crate::Config>::MaxChurnLimitUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidValues
        );
        assert_err!(
            Network::set_min_max_registered_nodes(
                origin(),
                1,
                <Test as crate::Config>::MaxRegisteredNodesUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidMaxRegisteredNodes
        );
        assert_err!(
            Network::set_max_unbondings(
                origin(),
                <Test as crate::Config>::MaxUnbondingsUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidMaxUnbondings
        );
        assert_err!(
            Network::set_max_swap_queue_calls_per_block(
                origin(),
                <Test as crate::Config>::MaxSwapCallsPerBlockUpperBound::get() + 1,
            ),
            Error::<Test>::InvalidValues
        );
    });
}

// === Pause/Unpause Tests ===

#[test]
fn test_collective_pause() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        // Pause should succeed with collective origin
        assert_ok!(Network::pause(RuntimeOrigin::from(
            pallet_collective::RawOrigin::Members(2, 3)
        )));

        assert_eq!(NetworkPauseStartBlock::<Test>::get(), Some(1));

        // Verify event emitted
        assert_eq!(*network_events().last().unwrap(), Event::SetTxPause {});
    });
}

#[test]
fn test_collective_pause_fails_without_majority() {
    new_test_ext().execute_with(|| {
        // Should fail with regular signed origin
        assert_err!(
            Network::pause(RuntimeOrigin::signed(account(1))),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_collective_unpause() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        // First pause
        assert_ok!(Network::pause(RuntimeOrigin::from(
            pallet_collective::RawOrigin::Members(2, 3)
        )));

        System::set_block_number(11);

        // Then unpause
        assert_ok!(Network::unpause(RuntimeOrigin::from(
            pallet_collective::RawOrigin::Members(2, 3)
        )));

        assert_eq!(OverwatchEpochStartBlock::<Test>::get(), 10);
        assert_eq!(NetworkPauseStartBlock::<Test>::get(), None);
        let events = network_events();
        assert_eq!(
            events.get(events.len() - 2),
            Some(&Event::OverwatchEpochResumed {
                epoch: 0,
                start_block: 10,
            })
        );

        // Verify event emitted
        assert_eq!(*events.last().unwrap(), Event::SetTxUnpause {});
    });
}

// === Removal Function Tests ===

#[test]
fn test_collective_remove_subnet() {
    new_test_ext().execute_with(|| {
        let subnet_name: Vec<u8> = "test-subnet".into();
        let deposit_amount: u128 = 10000000000000000000000;
        let stake_amount: u128 = MinSubnetMinStake::<Test>::get();

        // Build subnet
        build_activated_subnet(subnet_name.clone(), 0, 0, deposit_amount, stake_amount);
        let subnet_id = SubnetName::<Test>::get(subnet_name).unwrap();

        // Remove subnet with collective origin (super majority required)
        assert_ok!(Network::collective_remove_subnet(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            subnet_id
        ));
    });
}

#[test]
fn test_collective_remove_subnet_fails_without_super_majority() {
    new_test_ext().execute_with(|| {
        let subnet_name: Vec<u8> = "test-subnet".into();
        let deposit_amount: u128 = 10000000000000000000000;
        let stake_amount: u128 = MinSubnetMinStake::<Test>::get();

        build_activated_subnet(subnet_name.clone(), 0, 0, deposit_amount, stake_amount);
        let subnet_id = SubnetName::<Test>::get(subnet_name).unwrap();

        // Should fail with regular majority
        assert_err!(
            Network::collective_remove_subnet(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                subnet_id
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

// === Parameter Setter Tests ===

#[test]
fn test_set_subnet_owner_percentage() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 15000000000000000; // 1.5%

        // Set with super majority
        assert_ok!(Network::set_subnet_owner_percentage(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        // Verify storage updated
        assert_eq!(SubnetOwnerPercentage::<Test>::get(), new_value);

        // Verify event
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetOwnerPercentage(new_value)
        );
    });
}

#[test]
fn test_set_subnet_owner_percentage_fails_without_super_majority() {
    new_test_ext().execute_with(|| {
        assert_err!(
            Network::set_subnet_owner_percentage(
                RuntimeOrigin::signed(account(1)),
                15000000000000000
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_subnet_reward_capacitor_release_percentage() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);
        let percentage_factor = Network::percentage_factor_as_u128();
        assert_eq!(
            crate::SubnetRewardCapacitorReleasePercentage::<Test>::get(),
            percentage_factor / 10
        );

        for value in [0, percentage_factor / 4, percentage_factor] {
            assert_ok!(Network::set_subnet_reward_capacitor_release_percentage(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                value,
            ));
            assert_eq!(
                crate::SubnetRewardCapacitorReleasePercentage::<Test>::get(),
                value
            );
            System::assert_last_event(RuntimeEvent::Network(
                Event::SetSubnetRewardCapacitorReleasePercentage(value),
            ));
        }
    });
}

#[test]
fn test_capacitor_release_percentage_rejects_bad_origin_and_invalid_percent() {
    new_test_ext().execute_with(|| {
        let percentage_factor = Network::percentage_factor_as_u128();
        for origin in [
            RuntimeOrigin::signed(account(1)),
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
        ] {
            assert_noop!(
                Network::set_subnet_reward_capacitor_release_percentage(origin, percentage_factor),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        for value in [percentage_factor + 1, u128::MAX] {
            assert_noop!(
                Network::set_subnet_reward_capacitor_release_percentage(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    value,
                ),
                Error::<Test>::InvalidPercent
            );
        }
    });
}

#[test]
fn test_set_max_subnets() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value = NetworkMaxPhysicalSubnetsUpperBound::get().saturating_sub(1);

        assert_ok!(Network::set_max_subnets(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxSubnets::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSubnets(new_value)
        );
    });
}

#[test]
fn test_set_max_subnets_reserves_slot_for_rotation_subnet() {
    new_test_ext().execute_with(|| {
        let physical_subnet_slots = EpochLength::get().saturating_sub(DesignatedEpochSlots::get());
        let bounded_subnet_slots =
            physical_subnet_slots.min(NetworkMaxPhysicalSubnetsUpperBound::get());
        let largest_valid_max = bounded_subnet_slots.saturating_sub(1);
        let collective_origin = || RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5));

        assert_ok!(Network::set_max_subnets(
            collective_origin(),
            largest_valid_max
        ));
        assert_eq!(MaxSubnets::<Test>::get(), largest_valid_max);

        // The configured physical bound itself leaves no slot for the documented n+1 rotation.
        assert_err!(
            Network::set_max_subnets(collective_origin(), bounded_subnet_slots),
            Error::<Test>::InvalidMaxSubnets
        );
        assert_eq!(MaxSubnets::<Test>::get(), largest_valid_max);
    });
}

#[test]
fn test_set_min_registration_cost() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 5000000000000000000000; // 5000 tokens

        assert_ok!(Network::set_min_registration_cost(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MinRegistrationCost::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinRegistrationCost(new_value)
        );
    });
}

#[test]
fn test_set_registration_cost_alpha() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 60000000000000000; // 6%

        assert_ok!(Network::set_registration_cost_alpha(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(RegistrationCostAlpha::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetRegistrationCostAlpha(new_value)
        );
    });
}

#[test]
fn test_set_min_subnet_delegate_stake_balance() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        assert_eq!(
            MinSubnetDelegateStakeBalance::<Test>::get(),
            100_000_000_000_000_000_000
        );

        let new_value: u128 = 250_000_000_000_000_000_000;

        assert_ok!(Network::set_min_subnet_delegate_stake_balance(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(5, 5)),
            new_value
        ));

        assert_eq!(MinSubnetDelegateStakeBalance::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinSubnetDelegateStakeBalance(new_value)
        );
    });
}

#[test]
fn test_set_churn_limits() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 1;
        let max: u32 = 5;

        assert_ok!(Network::set_churn_limits(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinChurnLimit::<Test>::get(), min);
        assert_eq!(MaxChurnLimit::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetChurnLimits(min, max)
        );
    });
}

#[test]
fn test_set_min_delegate_stake_deposit() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 100000000000000000000; // 100 tokens

        assert_ok!(Network::set_min_delegate_stake_deposit(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MinDelegateStakeDeposit::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinDelegateStakeDeposit(new_value)
        );
    });
}

#[test]
fn test_set_base_validator_reward() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 20); // 5%

        assert_ok!(Network::set_base_validator_reward(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(BaseValidatorReward::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetBaseValidatorReward(new_value)
        );
    });
}

#[test]
fn test_set_overwatch_epoch_length_multiplier() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 10;

        assert_ok!(Network::set_overwatch_epoch_length_multiplier(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(OverwatchEpochLengthMultiplier::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchEpochLengthMultiplier(new_value)
        );
    });
}

#[test]
fn test_set_overwatch_commit_cutoff_percent() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(7, 10); // 70%

        assert_ok!(Network::set_overwatch_commit_cutoff_percent(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(OverwatchCommitCutoffPercent::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchCommitCutoffPercent(new_value)
        );

        assert_err!(
            Network::set_overwatch_commit_cutoff_percent(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                <Test as crate::Config>::MaxOverwatchCommitCutoffPercent::get().saturating_add(1),
            ),
            Error::<Test>::InvalidPercent
        );

        for unusable_cutoff in [0, 1, Network::percentage_factor_as_u128()] {
            assert_err!(
                Network::set_overwatch_commit_cutoff_percent(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    unusable_cutoff,
                ),
                Error::<Test>::InvalidPercent
            );
        }
    });
}

// === Edge Case Tests ===

#[test]
fn test_set_parameter_with_invalid_origin_fails() {
    new_test_ext().execute_with(|| {
        // Try various admin functions with wrong origin
        assert_err!(
            Network::set_max_subnets(RuntimeOrigin::signed(account(1)), 20),
            sp_runtime::DispatchError::BadOrigin
        );

        assert_err!(
            Network::set_min_registration_cost(RuntimeOrigin::signed(account(1)), 5000),
            sp_runtime::DispatchError::BadOrigin
        );

        assert_err!(
            Network::set_churn_limits(RuntimeOrigin::signed(account(1)), 1, 5),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_multiple_parameter_updates() {
    new_test_ext().execute_with(|| {
        // Update multiple parameters in sequence
        let new_max_subnets = NetworkMaxPhysicalSubnetsUpperBound::get().saturating_sub(2);
        assert_ok!(Network::set_max_subnets(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_max_subnets
        ));

        assert_ok!(Network::set_base_validator_reward(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            60000000000000000
        ));

        // Verify all updated
        assert_eq!(MaxSubnets::<Test>::get(), new_max_subnets);
        assert_eq!(BaseValidatorReward::<Test>::get(), 60000000000000000);
    });
}

// === Additional Parameter Setter Tests ===

#[test]
fn test_set_max_bootnodes() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 15;

        assert_ok!(Network::set_max_bootnodes(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(MaxBootnodes::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxBootnodes(new_value)
        );
    });
}

#[test]
fn test_set_max_subnet_bootnodes_access() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 10;

        assert_ok!(Network::set_max_subnet_bootnodes_access(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(MaxSubnetBootnodeAccess::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSubnetBootnodeAccess(new_value)
        );
    });
}

#[test]
fn test_set_registration_cost_delay_blocks() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 1000;

        assert_ok!(Network::set_registration_cost_delay_blocks(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(RegistrationCostDecayBlocks::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetRegistrationCostDecayBlocks(new_value)
        );
    });
}

#[test]
fn test_set_new_registration_cost_multiplier() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 2000000000000000000; // 2.0

        assert_ok!(Network::set_new_registration_cost_multiplier(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(NewRegistrationCostMultiplier::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNewRegistrationCostMultiplier(new_value)
        );
    });
}

#[test]
fn test_set_churn_limit_multipliers() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 1;
        let max: u32 = 10;

        assert_ok!(Network::set_churn_limit_multipliers(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinChurnLimitMultiplier::<Test>::get(), min);
        assert_eq!(MaxChurnLimitMultiplier::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetChurnLimitMultipliers(min, max)
        );

        assert_err!(
            Network::set_churn_limit_multipliers(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                0,
                max,
            ),
            Error::<Test>::InvalidValues
        );
    });
}

#[test]
fn test_set_queue_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 2;
        let max: u32 = 10;

        assert_ok!(Network::set_queue_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinQueueEpochs::<Test>::get(), min);
        assert_eq!(MaxQueueEpochs::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetQueueEpochs(min, max)
        );
    });
}

#[test]
fn test_set_subnet_activation_enactment_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 3;
        let current = SubnetEnactmentEpochs::<Test>::get();
        assert!(new_value < current);

        // Shortening the enactment window (which removes Registered subnets) needs 4/5.
        assert_err!(
            Network::set_subnet_activation_enactment_epochs(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                new_value
            ),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_eq!(SubnetEnactmentEpochs::<Test>::get(), current);

        assert_ok!(Network::set_subnet_activation_enactment_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));
        assert_eq!(SubnetEnactmentEpochs::<Test>::get(), new_value);

        // Lengthening stays Majority-gated.
        assert_ok!(Network::set_subnet_activation_enactment_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            current
        ));
        assert_eq!(SubnetEnactmentEpochs::<Test>::get(), current);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetEnactmentEpochs(current)
        );
    });
}

#[test]
fn test_set_probation_rounds() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 2;
        let max: u32 = 15;

        assert_ok!(Network::set_probation_rounds(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinProbationRounds::<Test>::get(), min);
        assert_eq!(MaxProbationRounds::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetProbationRounds(min, max)
        );
    });
}

#[test]
fn test_set_subnet_stakes() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u128 = 1000000000000000000;
        let max: u128 = 100000000000000000000000;

        assert_ok!(Network::set_subnet_stakes(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            min,
            max
        ));

        assert_eq!(MinSubnetMinStake::<Test>::get(), min);
        assert_eq!(MaxSubnetMinStake::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetStakesLimits(min, max)
        );
    });
}

#[test]
fn test_set_delegate_stake_percentages() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u128 = test_percent(1, 10);
        let max: u128 = test_percent(9, 10);

        assert_ok!(Network::set_delegate_stake_percentages(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            min,
            max
        ));

        assert_eq!(MinDelegateStakePercentage::<Test>::get(), min);
        assert_eq!(MaxDelegateStakePercentage::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetDelegateStakePercentages(min, max)
        );
    });
}

#[test]
fn test_set_min_max_registered_nodes() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 5;
        let max: u32 = 50;

        assert_ok!(Network::set_min_max_registered_nodes(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            min,
            max
        ));

        assert_eq!(MinMaxRegisteredNodes::<Test>::get(), min);
        assert_eq!(MaxMaxRegisteredNodes::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinMaxRegisteredNodes(min, max)
        );
    });
}

#[test]
fn test_set_max_subnet_delegate_stake_rewards_percentage_change() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 20);

        assert_ok!(
            Network::set_max_subnet_delegate_stake_rewards_percentage_change(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                new_value
            )
        );

        assert_eq!(
            MaxSubnetDelegateStakeRewardsPercentageChange::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSubnetDelegateStakeRewardsPercentageChange(new_value)
        );
    });
}

#[test]
fn test_set_subnet_delegate_stake_rewards_update_period() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 100;

        assert_ok!(Network::set_subnet_delegate_stake_rewards_update_period(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(
            SubnetDelegateStakeRewardsUpdatePeriod::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetDelegateStakeRewardsUpdatePeriod(new_value)
        );
    });
}

#[test]
fn test_set_consensus_validator_identity_attestation_percentage() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        assert_eq!(
            ConsensusValidatorIdentityAttestationPercentage::<Test>::get(),
            test_percent(1, 10)
        );

        let value = test_percent(15, 100);

        assert_ok!(
            Network::set_consensus_validator_identity_attestation_percentage(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                value
            )
        );

        assert_eq!(
            ConsensusValidatorIdentityAttestationPercentage::<Test>::get(),
            value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetConsensusValidatorIdentityAttestationPercentage(value)
        );

        assert_err!(
            Network::set_consensus_validator_identity_attestation_percentage(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                0
            ),
            Error::<Test>::InvalidPercent
        );

        assert_err!(
            Network::set_consensus_validator_identity_attestation_percentage(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                Network::percentage_factor_as_u128() + 1
            ),
            Error::<Test>::InvalidPercent
        );

        assert_err!(
            Network::set_consensus_validator_identity_attestation_percentage(
                RuntimeOrigin::signed(account(1)),
                value
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_base_slash_percentage() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 10);

        assert_ok!(Network::set_base_slash_percentage(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(BaseSlashPercentage::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetBaseSlashPercentage(new_value)
        );

        assert_err!(
            Network::set_base_slash_percentage(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                Network::percentage_factor_as_u128() + 1
            ),
            Error::<Test>::InvalidPercent
        );
        assert_eq!(BaseSlashPercentage::<Test>::get(), new_value);
    });
}

#[test]
fn test_set_max_slash_amount() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 10000000000000000000000;

        assert_ok!(Network::set_max_slash_amount(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxSlashAmount::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSlashAmount(new_value)
        );
    });
}

#[test]
fn test_set_strong_rejection_threshold() {
    new_test_ext().execute_with(|| {
        System::set_block_number(1);
        assert_eq!(StrongRejectionThreshold::<Test>::get(), 333333333333333333);
        let supermajority = || RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5));
        let threshold = test_percent(3, 10);
        assert_ok!(Network::set_strong_rejection_threshold(
            supermajority(),
            threshold
        ));
        assert_eq!(StrongRejectionThreshold::<Test>::get(), threshold);
        assert_eq!(
            network_events().last(),
            Some(&Event::SetStrongRejectionThreshold { threshold })
        );
        for value in [
            0,
            <Test as crate::Config>::MinAttestationPercentage::get(),
            u128::MAX,
        ] {
            frame_support::assert_noop!(
                Network::set_strong_rejection_threshold(supermajority(), value),
                Error::<Test>::InvalidStrongRejectionThreshold
            );
        }
        frame_support::assert_noop!(
            Network::set_strong_rejection_threshold(RuntimeOrigin::signed(account(1)), threshold),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_network_max_stake_balance() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 1000000000000000000000000;

        assert_ok!(Network::set_network_max_stake_balance(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(NetworkMaxStakeBalance::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNetworkMaxStakeBalance(new_value)
        );
    });
}

#[test]
fn test_set_node_reward_rate_update_period() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 50;

        assert_ok!(Network::set_node_reward_rate_update_period(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(NodeRewardRateUpdatePeriod::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNodeRewardRateUpdatePeriod(new_value)
        );
    });
}

#[test]
fn test_set_max_reward_rate_decrease() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 10);

        assert_ok!(Network::set_max_reward_rate_decrease(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxRewardRateDecrease::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxRewardRateDecrease(new_value)
        );
    });
}

#[test]
fn test_set_subnet_distribution_power() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 1500000000000000000;

        assert_ok!(Network::set_subnet_distribution_power(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(SubnetDistributionPower::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetDistributionPower(new_value)
        );
    });
}

#[test]
fn test_set_delegate_stake_weight_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 1;

        assert_ok!(Network::set_delegate_stake_weight_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(DelegateStakeWeightFactor::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetDelegateStakeWeightFactor(new_value)
        );
    });
}

#[test]
fn test_set_consensus_validator_node_count_decay_update_interval() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        assert_eq!(
            ConsensusValidatorNodeCountDecayUpdateInterval::<Test>::get(),
            1
        );

        let new_value = 7;
        assert_ok!(
            Network::set_consensus_validator_node_count_decay_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                new_value
            )
        );

        assert_eq!(
            ConsensusValidatorNodeCountDecayUpdateInterval::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetConsensusValidatorNodeCountDecayUpdateInterval(new_value)
        );

        assert_ok!(
            Network::set_consensus_validator_node_count_decay_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                0
            )
        );
        assert_eq!(
            ConsensusValidatorNodeCountDecayUpdateInterval::<Test>::get(),
            0
        );

        assert_err!(
            Network::set_consensus_validator_node_count_decay_update_interval(
                RuntimeOrigin::signed(account(1)),
                new_value
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_consensus_validator_stake_weight_power_update_interval() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        assert_eq!(
            ConsensusValidatorStakeWeightPowerUpdateInterval::<Test>::get(),
            1
        );

        let new_value = 7;
        assert_ok!(
            Network::set_consensus_validator_stake_weight_power_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                new_value
            )
        );

        assert_eq!(
            ConsensusValidatorStakeWeightPowerUpdateInterval::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetConsensusValidatorStakeWeightPowerUpdateInterval(new_value)
        );

        assert_ok!(
            Network::set_consensus_validator_stake_weight_power_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                0
            )
        );
        assert_eq!(
            ConsensusValidatorStakeWeightPowerUpdateInterval::<Test>::get(),
            0
        );

        assert_err!(
            Network::set_consensus_validator_stake_weight_power_update_interval(
                RuntimeOrigin::signed(account(1)),
                new_value
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_min_max_consensus_validator_stake_weight_power() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let percentage_factor = Network::percentage_factor_as_u128();
        assert_eq!(MinConsensusValidatorStakeWeightPower::<Test>::get(), 0);
        assert_eq!(
            MaxConsensusValidatorStakeWeightPower::<Test>::get(),
            percentage_factor
        );

        let min = test_percent(1, 4);
        let max = test_percent(3, 4);
        assert_ok!(Network::set_min_max_consensus_validator_stake_weight_power(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            min,
            max
        ));
        assert_eq!(MinConsensusValidatorStakeWeightPower::<Test>::get(), min);
        assert_eq!(MaxConsensusValidatorStakeWeightPower::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinMaxConsensusValidatorStakeWeightPower(min, max)
        );

        assert_ok!(Network::set_min_max_consensus_validator_stake_weight_power(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            0,
            0
        ));
        assert_eq!(MinConsensusValidatorStakeWeightPower::<Test>::get(), 0);
        assert_eq!(MaxConsensusValidatorStakeWeightPower::<Test>::get(), 0);

        assert_err!(
            Network::set_min_max_consensus_validator_stake_weight_power(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                max,
                min
            ),
            Error::<Test>::InvalidValues
        );
        assert_err!(
            Network::set_min_max_consensus_validator_stake_weight_power(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                0,
                percentage_factor + 1
            ),
            Error::<Test>::InvalidPercent
        );
        assert_err!(
            Network::set_min_max_consensus_validator_stake_weight_power(
                RuntimeOrigin::signed(account(1)),
                min,
                max
            ),
            sp_runtime::DispatchError::BadOrigin
        );
    });
}

#[test]
fn test_set_validator_node_delegate_stake_weight_update_interval() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        assert_eq!(
            ValidatorNodeDelegateStakeWeightUpdateInterval::<Test>::get(),
            1
        );

        let new_value = 7;
        assert_ok!(
            Network::set_validator_node_delegate_stake_weight_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                new_value
            )
        );

        assert_eq!(
            ValidatorNodeDelegateStakeWeightUpdateInterval::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetValidatorNodeDelegateStakeWeightUpdateInterval(new_value)
        );

        assert_ok!(
            Network::set_validator_node_delegate_stake_weight_update_interval(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                0
            )
        );
        assert_eq!(
            ValidatorNodeDelegateStakeWeightUpdateInterval::<Test>::get(),
            0
        );
    });
}

#[test]
fn test_set_max_overwatch_nodes() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 50;

        assert_err!(
            Network::set_max_overwatch_nodes(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                NetworkMaxOverwatchNodesUpperBound::get().saturating_add(1),
            ),
            Error::<Test>::MaxOverwatchNodes
        );

        assert_ok!(Network::set_max_overwatch_nodes(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxOverwatchNodes::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxOverwatchNodes(new_value)
        );
    });
}

#[test]
fn test_set_overwatch_min_stake_balance() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 10000000000000000000000;

        assert_ok!(Network::set_overwatch_min_stake_balance(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(OverwatchMinStakeBalance::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchMinStakeBalance(new_value)
        );
    });
}

#[test]
fn test_set_subnet_node_limits() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u32 = 5;
        let max = <Test as crate::Config>::MaxSubnetNodesUpperBound::get();

        assert_ok!(Network::set_subnet_node_limits(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            min,
            max,
            64
        ));

        assert_eq!(MinSubnetNodes::<Test>::get(), min);
        assert_eq!(MaxAttestationSubnetNodes::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SubnetNodeLimitsUpdated {
                min,
                max_attestation: max,
                max_matrix: 64
            }
        );
    });
}

#[test]
fn test_set_subnet_node_limits_rejects_above_runtime_upper_bound() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let previous_min = MinSubnetNodes::<Test>::get();
        let previous_max = MaxAttestationSubnetNodes::<Test>::get();
        let upper_bound = <Test as crate::Config>::MaxSubnetNodesUpperBound::get();

        assert_err!(
            Network::set_subnet_node_limits(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                5,
                upper_bound + 1,
                64,
            ),
            Error::<Test>::InvalidMaxSubnetNodes
        );

        assert_eq!(MinSubnetNodes::<Test>::get(), previous_min);
        assert_eq!(MaxAttestationSubnetNodes::<Test>::get(), previous_max);
    });
}

#[test]
fn test_set_tx_rate_limit() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 5;

        assert_ok!(Network::set_tx_rate_limit(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(TxRateLimit::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetTxRateLimit(new_value)
        );
    });
}

#[test]
fn test_set_delegate_stake_subnet_removal_interval() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 50;

        assert_ok!(Network::set_delegate_stake_subnet_removal_interval(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(DelegateStakeSubnetRemovalInterval::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetDelegateStakeSubnetRemovalInterval(new_value)
        );
    });
}

#[test]
fn test_set_subnet_removal_intervals() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        for (activation_cooldown_epochs, check_interval_epochs) in [(10, 10), (20, 10), (0, 10)] {
            assert_ok!(Network::set_subnet_removal_intervals(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                activation_cooldown_epochs,
                check_interval_epochs,
            ));

            assert_eq!(
                SubnetRemovalActivationCooldown::<Test>::get(),
                activation_cooldown_epochs
            );
            assert_eq!(
                SubnetRemovalCheckInterval::<Test>::get(),
                check_interval_epochs
            );
            assert_eq!(
                *network_events().last().unwrap(),
                Event::SetSubnetRemovalIntervals(activation_cooldown_epochs, check_interval_epochs)
            );
        }

        assert_err!(
            Network::set_subnet_removal_intervals(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                10,
                0,
            ),
            Error::<Test>::InvalidSubnetRemovalCheckInterval
        );
        assert_eq!(SubnetRemovalActivationCooldown::<Test>::get(), 0);
        assert_eq!(SubnetRemovalCheckInterval::<Test>::get(), 10);
    });
}

#[test]
fn test_set_delegate_stake_cooldown_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 5;

        assert_ok!(Network::set_delegate_stake_cooldown_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(DelegateStakeCooldownEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetDelegateStakeCooldownEpochs(new_value)
        );
    });
}

#[test]
fn test_set_node_delegate_stake_cooldown_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 5;

        assert_ok!(Network::set_node_delegate_stake_cooldown_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(NodeDelegateStakeCooldownEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNodeDelegateStakeCooldownEpochs(new_value)
        );
    });
}

#[test]
fn test_set_min_stake_cooldown_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 3;

        assert_ok!(Network::set_min_stake_cooldown_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(StakeCooldownEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetStakeCooldownEpochs(new_value)
        );
    });
}

#[test]
fn test_set_max_unbondings() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 100;

        assert_ok!(Network::set_max_unbondings(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxUnbondings::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxUnbondings(new_value)
        );
    });
}

#[test]
fn test_set_max_swap_queue_calls_per_block() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 20;

        assert_ok!(Network::set_max_swap_queue_calls_per_block(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MaxSwapQueueCallsPerBlock::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSwapQueueCallsPerBlock(new_value)
        );

        let too_large =
            <Test as crate::Config>::MaxSwapCallsPerBlockUpperBound::get().saturating_add(1);
        assert_err!(
            Network::set_max_swap_queue_calls_per_block(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                too_large
            ),
            Error::<Test>::InvalidValues
        );
    });
}

// === Collective Removal Tests ===

#[test]
fn test_collective_remove_subnet_node() {
    new_test_ext().execute_with(|| {
        let subnet_name: Vec<u8> = "test-subnet".into();
        let deposit_amount: u128 = 10000000000000000000000;
        let stake_amount: u128 = MinSubnetMinStake::<Test>::get();

        build_activated_subnet(subnet_name.clone(), 0, 4, deposit_amount, stake_amount);
        let subnet_id = SubnetName::<Test>::get(subnet_name).unwrap();
        let subnet_node_id = 1;
        let validator_id = SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id).unwrap();

        // Whole-subnet cleanup intentionally leaves validator-wide indexes for the validator's
        // next registration, self-removal or allocation update. A collective removal must not sweep
        // those unrelated stale entries.
        let stale_subnet_id = subnet_id.saturating_add(1_000_000);
        let stale_subnet_node_id = 1_000_000;
        assert!(!SubnetsData::<Test>::contains_key(stale_subnet_id));
        ValidatorSubnetNodes::<Test>::mutate(validator_id, |nodes_by_subnet| {
            nodes_by_subnet
                .entry(stale_subnet_id)
                .or_default()
                .insert(stale_subnet_node_id);
        });
        TotalValidatorNodes::<Test>::mutate(validator_id, |count| *count = count.saturating_add(1));
        ValidatorNodeDelegateStakeWeights::<Test>::mutate(validator_id, |weights| {
            weights.insert(
                (subnet_id, subnet_node_id),
                Network::percentage_factor_as_u128() - 1,
            );
            weights.insert((stale_subnet_id, stale_subnet_node_id), 1);
        });
        let total_validator_nodes_before = TotalValidatorNodes::<Test>::get(validator_id);

        // Remove a subnet node with super majority
        assert_ok!(Network::collective_remove_subnet_node(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            subnet_id,
            subnet_node_id
        ));

        let validator_nodes = ValidatorSubnetNodes::<Test>::get(validator_id);
        assert!(!validator_nodes
            .get(&subnet_id)
            .is_some_and(|node_ids| node_ids.contains(&subnet_node_id)));
        assert!(validator_nodes
            .get(&stale_subnet_id)
            .is_some_and(|node_ids| node_ids.contains(&stale_subnet_node_id)));
        assert_eq!(
            TotalValidatorNodes::<Test>::get(validator_id),
            total_validator_nodes_before.saturating_sub(1)
        );
        let weights = ValidatorNodeDelegateStakeWeights::<Test>::get(validator_id);
        assert_eq!(weights.len(), 1);
        assert_eq!(weights[&(stale_subnet_id, stale_subnet_node_id)], 1);
    });
}

#[test]
fn test_collective_remove_overwatch_node() {
    new_test_ext().execute_with(|| {
        System::set_block_number(1);

        assert_err!(
            Network::collective_remove_overwatch_node(RuntimeOrigin::signed(account(1)), 1),
            sp_runtime::DispatchError::BadOrigin
        );
        let events_before_missing_removal = network_events();
        assert_err!(
            Network::collective_remove_overwatch_node(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                99,
            ),
            Error::<Test>::InvalidOverwatchNodeId
        );
        assert_eq!(network_events(), events_before_missing_removal);

        let validator_id = 7;
        manual_insert_validator(validator_id, 7, 8);
        OverwatchValidatorWhitelist::<Test>::insert(validator_id, ());
        let node_id = insert_overwatch_node(validator_id, None);

        // A 2/3 vote cannot create active-but-unapproved state.
        assert_err!(
            Network::set_overwatch_validator_whitelist(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                validator_id,
                false,
            ),
            Error::<Test>::ActiveOverwatchNodeCannotBeUnwhitelisted
        );
        assert!(OverwatchValidatorWhitelist::<Test>::contains_key(
            validator_id
        ));
        assert!(crate::OverwatchNodes::<Test>::contains_key(node_id));

        // Signed owner operations respect the network pause, while collective removal remains
        // available as an emergency governance action and reaches the same removal primitive.
        assert_ok!(Network::pause(RuntimeOrigin::from(
            pallet_collective::RawOrigin::Members(2, 3)
        )));
        assert_err!(
            Network::remove_overwatch_node(RuntimeOrigin::signed(account(7)), node_id),
            Error::<Test>::Paused
        );
        assert!(crate::OverwatchNodes::<Test>::contains_key(node_id));

        assert_err!(
            Network::collective_remove_overwatch_node(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
                node_id,
            ),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_ok!(Network::collective_remove_overwatch_node(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            node_id,
        ));
        assert!(!crate::OverwatchNodes::<Test>::contains_key(node_id));
        assert!(!OverwatchValidatorWhitelist::<Test>::contains_key(
            validator_id
        ));
        assert_eq!(
            crate::ValidatorOverwatchNodeId::<Test>::get(validator_id),
            None
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::CollectiveRemoveOverwatchNode(node_id)
        );
    });
}

#[test]
fn test_update_subnet_registration_whitelist_controls() {
    new_test_ext().execute_with(|| {
        let coldkey = account(42);
        let subnet_id = 7;

        assert_err!(
            Network::update_require_subnet_registration_whitelist(
                RuntimeOrigin::signed(account(1)),
                true
            ),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_err!(
            Network::update_subnet_registrant(
                RuntimeOrigin::signed(account(1)),
                coldkey.clone(),
                subnet_id,
                true,
            ),
            sp_runtime::DispatchError::BadOrigin
        );

        assert!(!RequireSubnetRegistrationWhitelist::<Test>::get());
        assert_ok!(Network::update_require_subnet_registration_whitelist(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            true,
        ));
        assert!(RequireSubnetRegistrationWhitelist::<Test>::get());

        assert!(!SubnetRegistrationWhitelist::<Test>::get(
            coldkey.clone(),
            subnet_id
        ));
        assert_ok!(Network::update_subnet_registrant(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            coldkey.clone(),
            subnet_id,
            true,
        ));
        assert!(SubnetRegistrationWhitelist::<Test>::get(
            coldkey.clone(),
            subnet_id
        ));

        assert_ok!(Network::update_subnet_registrant(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            coldkey.clone(),
            subnet_id,
            false,
        ));
        assert!(!SubnetRegistrationWhitelist::<Test>::get(
            coldkey, subnet_id
        ));
    });
}

// === Epoch and Timing Parameter Tests ===

#[test]
fn test_set_min_subnet_registration_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let registration_epochs = SubnetRegistrationEpochs::<Test>::get();
        let new_value: u32 = registration_epochs - 1;

        assert_ok!(Network::set_min_subnet_registration_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MinSubnetRegistrationEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinSubnetRegistrationEpochs(new_value)
        );
    });
}

#[test]
fn test_set_subnet_registration_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min_registration_epochs = MinSubnetRegistrationEpochs::<Test>::get();
        let new_value: u32 = min_registration_epochs + 1;

        assert_ok!(Network::set_subnet_registration_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(SubnetRegistrationEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetRegistrationEpochs(new_value)
        );
    });
}

#[test]
fn test_set_min_active_node_stake_epochs() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u32 = 3;

        assert_ok!(Network::set_min_active_node_stake_epochs(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MinActiveNodeStakeEpochs::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinActiveNodeStakeEpochs(new_value)
        );
    });
}

#[test]
fn test_set_base_node_burn_amount() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 1000000000000000000;

        assert_ok!(Network::set_base_node_burn_amount(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(BaseNodeBurnAmount::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetBaseNodeBurnAmount(new_value)
        );
    });
}

#[test]
fn test_set_node_burn_rates() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let origin = || RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3));
        let min = Network::percentage_factor_as_u128();
        let max = min.saturating_mul(5);

        assert_ok!(Network::set_node_burn_rates(origin(), min, max));

        assert_eq!(MinNodeBurnRate::<Test>::get(), min);
        assert_eq!(MaxNodeBurnRate::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNodeBurnRates(min, max)
        );

        assert_err!(
            Network::set_node_burn_rates(origin(), min, max + 1),
            Error::<Test>::InvalidPercent
        );
        assert_err!(
            Network::set_node_burn_rates(origin(), 0, max),
            Error::<Test>::InvalidValues
        );
        assert_err!(
            Network::set_node_burn_rates(origin(), min, min),
            Error::<Test>::InvalidValues
        );
    });
}

// === Validation and Reward Parameter Tests ===

#[test]
fn test_set_max_subnet_node_min_weight_decrease_reputation_threshold() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 10);

        assert_ok!(
            Network::set_max_subnet_node_min_weight_decrease_reputation_threshold(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                new_value
            )
        );

        assert_eq!(
            MaxSubnetNodeMinWeightDecreaseReputationThreshold::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMaxSubnetNodeMinWeightDecreaseReputationThreshold(new_value)
        );
    });
}

#[test]
fn test_set_validator_reward_k() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u64 = 5;

        assert_ok!(Network::set_validator_reward_k(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(ValidatorRewardK::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetValidatorRewardK(new_value)
        );
    });
}

#[test]
fn test_set_validator_reward_midpoint() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(3, 5);

        assert_ok!(Network::set_validator_reward_midpoint(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(ValidatorRewardMidpoint::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetValidatorRewardMidpoint(new_value)
        );
    });
}

#[test]
fn test_set_attestor_reward_exponent() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u64 = 3;

        assert_ok!(Network::set_attestor_reward_exponent(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(AttestorRewardExponent::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetAttestorRewardExponent(new_value)
        );
    });
}

#[test]
fn test_set_attestor_min_reward_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 5);

        assert_ok!(Network::set_attestor_min_reward_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(AttestorMinRewardFactor::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetAttestorMinRewardFactor(new_value)
        );
    });
}

// === Reputation Parameter Tests ===

#[test]
fn test_set_min_max_node_reputation() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u128 = 1;
        let max: u128 = 2;

        assert_ok!(Network::set_min_max_node_reputation(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinMinSubnetNodeReputation::<Test>::get(), min);
        assert_eq!(MaxMinSubnetNodeReputation::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNodeReputationLimits(min, max)
        );
    });
}

#[test]
fn test_set_min_max_node_reputation_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let min: u128 = 1;
        let max: u128 = 2;

        assert_ok!(Network::set_min_max_node_reputation_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            min,
            max
        ));

        assert_eq!(MinNodeReputationFactor::<Test>::get(), min);
        assert_eq!(MaxNodeReputationFactor::<Test>::get(), max);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNodeReputationFactors(min, max)
        );
    });
}

#[test]
fn test_set_min_subnet_reputation() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 2);

        // Raising the removal threshold requires the SuperMajority origin.
        assert_ok!(Network::set_min_subnet_reputation(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            new_value
        ));

        assert_eq!(MinSubnetReputation::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetMinSubnetReputation(new_value)
        );
    });
}

#[test]
fn test_majority_cannot_raise_min_subnet_reputation() {
    new_test_ext().execute_with(|| {
        let current = MinSubnetReputation::<Test>::get();
        let raised = Network::percentage_factor_as_u128();
        assert!(raised > current);

        assert_err!(
            Network::set_min_subnet_reputation(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                raised
            ),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_eq!(MinSubnetReputation::<Test>::get(), current);

        assert_ok!(Network::set_min_subnet_reputation(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            raised
        ));
        assert_eq!(MinSubnetReputation::<Test>::get(), raised);

        // Lowering the threshold cannot remove subnets and stays Majority-gated.
        assert_ok!(Network::set_min_subnet_reputation(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            current
        ));
        assert_eq!(MinSubnetReputation::<Test>::get(), current);
    });
}

#[test]
fn test_set_not_in_consensus_subnet_reputation_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(95, 100);

        assert_ok!(Network::set_not_in_consensus_subnet_reputation_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(
            NotInConsensusSubnetReputationFactor::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetNotInConsensusSubnetReputationFactor(new_value)
        );
    });
}

#[test]
fn test_set_less_than_min_nodes_subnet_reputation_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 980000000000000000;

        assert_ok!(Network::set_less_than_min_nodes_subnet_reputation_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(
            LessThanMinNodesSubnetReputationFactor::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetLessThanMinNodesSubnetReputationFactor(new_value)
        );
    });
}

#[test]
fn test_set_validator_proposal_absent_subnet_reputation_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(9, 10);

        assert_ok!(
            Network::set_validator_proposal_absent_subnet_reputation_factor(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                new_value
            )
        );

        assert_eq!(
            ValidatorAbsentSubnetReputationFactor::<Test>::get(),
            new_value
        );
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetValidatorAbsentSubnetReputationFactor(new_value)
        );
    });
}

#[test]
fn test_set_in_consensus_subnet_reputation_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = 1;

        assert_ok!(Network::set_in_consensus_subnet_reputation_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(InConsensusSubnetReputationFactor::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetInConsensusSubnetReputationFactor(new_value)
        );
    });
}

// === Weight Factor Tests ===

#[test]
fn test_set_overwatch_weight_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let new_value: u128 = test_percent(1, 5);

        assert_ok!(Network::set_overwatch_weight_factor(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            new_value
        ));

        assert_eq!(OverwatchWeightFactor::<Test>::get(), new_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchWeightFactor(new_value)
        );
    });
}

#[test]
fn test_set_overwatch_stake_weight_factor() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let origin = || RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3));
        let min_value = test_percent(9, 10);
        let max_value = Network::percentage_factor_as_u128();

        assert_ok!(Network::set_overwatch_stake_weight_factor(
            origin(),
            min_value
        ));
        assert_ok!(Network::set_overwatch_stake_weight_factor(
            origin(),
            max_value
        ));

        assert_eq!(OverwatchStakeWeightFactor::<Test>::get(), max_value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchStakeWeightFactor(max_value)
        );

        assert_err!(
            Network::set_overwatch_stake_weight_factor(origin(), min_value - 1),
            Error::<Test>::InvalidPercent
        );
        assert_err!(
            Network::set_overwatch_stake_weight_factor(origin(), max_value + 1),
            Error::<Test>::InvalidPercent
        );
    });
}

#[test]
fn test_set_subnet_weight_factors() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let value = SubnetWeightFactorsData {
            delegate_stake: test_percent(2, 5),
            node_count: test_percent(3, 10),
            net_flow: test_percent(3, 10),
        };

        assert_ok!(Network::set_subnet_weight_factors(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            value.clone()
        ));

        assert_eq!(SubnetWeightFactors::<Test>::get(), value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetSubnetWeightFactors(value)
        );
    });
}

#[test]
fn test_subnet_weight_factors_require_exactly_one_hundred_percent() {
    new_test_ext().execute_with(|| {
        System::set_block_number(1);
        let full = Network::percentage_factor_as_u128();
        let original = SubnetWeightFactors::<Test>::get();
        assert_eq!(
            original.delegate_stake + original.node_count + original.net_flow,
            full
        );
        for (delegate_stake, node_count, net_flow) in [
            (0, 0, 0),
            (full * 2 / 5, full * 2 / 5, 0),
            (full / 2, full / 2 - 1, 0),
            (full / 2, full / 2, 1),
            (u128::MAX, 1, 0),
            (0, u128::MAX, u128::MAX),
        ] {
            frame_support::assert_noop!(
                Network::set_subnet_weight_factors(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                    SubnetWeightFactorsData {
                        delegate_stake,
                        node_count,
                        net_flow
                    },
                ),
                Error::<Test>::InvalidPercent
            );
            assert_eq!(SubnetWeightFactors::<Test>::get(), original);
        }
        // Individual factors may be zero; only the combined total must equal 100%.
        for (delegate_stake, node_count, net_flow) in [
            (full, 0, 0),
            (0, full, 0),
            (0, 0, full),
            (full / 2, full / 2, 0),
        ] {
            let value = SubnetWeightFactorsData {
                delegate_stake,
                node_count,
                net_flow,
            };
            assert_ok!(Network::set_subnet_weight_factors(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                value.clone(),
            ));
            assert_eq!(SubnetWeightFactors::<Test>::get(), value);
        }
    });
}

#[test]
fn test_set_default_overwatch_subnet_weight() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let value = Network::percentage_factor_as_u128() / 2;

        assert_ok!(Network::set_default_overwatch_subnet_weight(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            value
        ));

        assert_eq!(DefaultOverwatchSubnetWeight::<Test>::get(), value);
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetDefaultOverwatchSubnetWeight(value)
        );

        assert_err!(
            Network::set_default_overwatch_subnet_weight(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                Network::percentage_factor_as_u128() + 1
            ),
            Error::<Test>::InvalidPercent
        );
    });
}

#[test]
fn test_set_overwatch_validator_whitelist() {
    new_test_ext().execute_with(|| {
        System::set_block_number(System::block_number() + 1);

        let validator_id = 7;

        assert_err!(
            Network::set_overwatch_validator_whitelist(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                validator_id,
                true
            ),
            Error::<Test>::InvalidValidatorId
        );

        manual_insert_validator(validator_id, 7, 8);

        assert_ok!(Network::set_overwatch_validator_whitelist(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            validator_id,
            true
        ));

        assert!(OverwatchValidatorWhitelist::<Test>::contains_key(
            validator_id
        ));
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchValidatorWhitelist(validator_id, true)
        );

        assert_ok!(Network::set_overwatch_validator_whitelist(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
            validator_id,
            false
        ));

        assert!(!OverwatchValidatorWhitelist::<Test>::contains_key(
            validator_id
        ));
        assert_eq!(
            *network_events().last().unwrap(),
            Event::SetOverwatchValidatorWhitelist(validator_id, false)
        );
    });
}

#[test]
fn probation_round_bounds_reject_zero_reversed_and_unauthorized_updates() {
    new_test_ext().execute_with(|| {
        let before = (
            MinProbationRounds::<Test>::get(),
            MaxProbationRounds::<Test>::get(),
        );
        for (min, max) in [(0, 0), (0, 2), (2, 2), (3, 2)] {
            assert_err!(
                Network::set_probation_rounds(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(2, 3)),
                    min,
                    max,
                ),
                Error::<Test>::InvalidValues
            );
            assert_eq!(
                (
                    MinProbationRounds::<Test>::get(),
                    MaxProbationRounds::<Test>::get()
                ),
                before
            );
        }
        assert_err!(
            Network::set_probation_rounds(RuntimeOrigin::signed(account(1)), 1, 2),
            sp_runtime::DispatchError::BadOrigin
        );
        assert_eq!(
            (
                MinProbationRounds::<Test>::get(),
                MaxProbationRounds::<Test>::get()
            ),
            before
        );
    });
}

#[test]
fn node_limits_require_collective_and_valid_ranges_for_both_mechanisms() {
    new_test_ext().execute_with(|| {
        System::set_block_number(1);
        for origin in [
            RuntimeOrigin::signed(account(1)),
            RuntimeOrigin::root(),
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
        ] {
            assert_noop!(
                Network::set_subnet_node_limits(origin, 3, 256, 64),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        for (min, attestation, matrix) in [(0, 256, 64), (2, 256, 64), (4, 3, 64), (4, 256, 3)] {
            assert_noop!(
                Network::set_subnet_node_limits(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    min,
                    attestation,
                    matrix,
                ),
                Error::<Test>::InvalidValues
            );
        }
        for (attestation, matrix) in [(513, 64), (256, 129)] {
            assert_noop!(
                Network::set_subnet_node_limits(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    3,
                    attestation,
                    matrix,
                ),
                Error::<Test>::InvalidMaxSubnetNodes
            );
        }
        assert_ok!(Network::set_subnet_node_limits(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            3,
            3,
            3,
        ));
        assert_eq!(MinSubnetNodes::<Test>::get(), 3);
        assert_eq!(MaxAttestationSubnetNodes::<Test>::get(), 3);
        assert_eq!(MaxMatrixSubnetNodes::<Test>::get(), 3);
    });
}

#[test]
fn collective_node_cap_setters_update_only_the_selected_cap() {
    for matrix in [false, true] {
        new_test_ext().execute_with(|| {
            System::set_block_number(1);
            assert_ok!(Network::set_subnet_node_limits(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                5,
                256,
                64,
            ));
            let upper = if matrix {
                <Test as crate::Config>::MaxMatrixSubnetNodesUpperBound::get()
            } else {
                <Test as crate::Config>::MaxSubnetNodesUpperBound::get()
            };
            for value in [5, upper] {
                let origin = RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5));
                if matrix {
                    assert_ok!(Network::set_max_matrix_subnet_nodes(origin, value));
                    assert_eq!(MaxMatrixSubnetNodes::<Test>::get(), value);
                    assert_eq!(MaxAttestationSubnetNodes::<Test>::get(), 256);
                    assert_eq!(
                        *network_events().last().unwrap(),
                        Event::MaxMatrixSubnetNodesUpdated { value }
                    );
                } else {
                    assert_ok!(Network::set_max_attestation_subnet_nodes(origin, value));
                    assert_eq!(MaxAttestationSubnetNodes::<Test>::get(), value);
                    assert_eq!(MaxMatrixSubnetNodes::<Test>::get(), 64);
                    assert_eq!(
                        *network_events().last().unwrap(),
                        Event::MaxAttestationSubnetNodesUpdated { value }
                    );
                }
                assert_eq!(MinSubnetNodes::<Test>::get(), 5);
            }
        });
    }
}

#[test]
fn collective_node_cap_setters_enforce_origin_and_current_bounds_atomically() {
    for matrix in [false, true] {
        new_test_ext().execute_with(|| {
            System::set_block_number(1);
            crate::SubnetOwner::<Test>::insert(1, account(1));
            assert_ok!(Network::set_subnet_node_limits(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                5,
                256,
                64,
            ));
            let set = |origin, value| {
                if matrix {
                    Network::set_max_matrix_subnet_nodes(origin, value)
                } else {
                    Network::set_max_attestation_subnet_nodes(origin, value)
                }
            };
            for origin in [
                RuntimeOrigin::signed(account(1)),
                RuntimeOrigin::none(),
                RuntimeOrigin::root(),
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
            ] {
                assert_noop!(set(origin, 6), sp_runtime::DispatchError::BadOrigin);
            }
            let upper = if matrix {
                <Test as crate::Config>::MaxMatrixSubnetNodesUpperBound::get()
            } else {
                <Test as crate::Config>::MaxSubnetNodesUpperBound::get()
            };
            for (value, error) in [
                (0, Error::<Test>::InvalidValues),
                (4, Error::<Test>::InvalidValues),
                (upper + 1, Error::<Test>::InvalidMaxSubnetNodes),
                (u32::MAX, Error::<Test>::InvalidMaxSubnetNodes),
            ] {
                assert_noop!(
                    set(
                        RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                        value
                    ),
                    error
                );
            }
        });
    }
}

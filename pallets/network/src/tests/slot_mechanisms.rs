use super::{matrix, mock::*, test_utils::*};
use crate::*;
use codec::Encode;
use frame_support::{
    assert_ok, assert_storage_noop,
    weights::{Weight, WeightMeter},
};

fn ready_matrix_slot() -> (u32, u32) {
    let (subnet, epoch) = matrix::fixture();
    matrix::submit(subnet, epoch, &[1, 2, 3, 4]);
    // Foreign Attestation accounting must not select or inflate a Matrix slot.
    SubnetConsensusSubmissionMaxItems::<Test>::insert(subnet, epoch, u32::MAX);
    NodeRegistrationsThisEpoch::<Test>::insert(subnet, 3);
    set_block_to_subnet_slot_epoch(epoch + 1, subnet);
    (subnet, epoch)
}

fn matrix_budget() -> Weight {
    Network::subnet_lifecycle_read_weight().saturating_add(Network::matrix_slot_weight())
}

#[test]
fn matrix_exact_budget_settles_and_opens_without_attestation_or_optional_maintenance() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = ready_matrix_slot();
        let previous_policy = MatrixRounds::<Test>::get(subnet, epoch).unwrap().policy;
        let owner_percentage =
            previous_policy.subnet_owner_percentage + PERCENTAGE_FACTOR_U128 / 100;
        SubnetOwnerPercentage::<Test>::put(owner_percentage);
        assert_ok!(Network::owner_update_min_subnet_node_reputation(
            RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
            subnet,
            previous_policy.min_subnet_node_reputation + 1,
        ));
        let mut meter = WeightMeter::with_limit(matrix_budget());
        assert_eq!(
            Network::run_assigned_subnet_slot(&mut meter, epoch + 1, subnet),
            Some(Weight::zero())
        );
        assert_eq!(meter.consumed(), matrix_budget());
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Accepted
        );
        assert_eq!(
            ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
            Some(true)
        );
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .nodes
                .len(),
            4
        );
        assert!(!SubnetElectedValidator::<Test>::contains_key(
            subnet,
            epoch + 1
        ));
        let policy: MatrixPolicySnapshot =
            MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap().policy;
        assert_eq!(policy, Network::matrix_policy_snapshot(subnet));
        assert_eq!(policy.subnet_owner_percentage, owner_percentage);
        assert_eq!(
            policy.min_subnet_node_reputation,
            previous_policy.min_subnet_node_reputation + 1
        );
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch).unwrap().policy,
            previous_policy
        );
        assert_eq!(
            SubnetConsensusSubmissionMaxItems::<Test>::get(subnet, epoch),
            u32::MAX
        );
        // Burn maintenance was not admitted after exhausting the mandatory budget.
        assert_eq!(NodeRegistrationsThisEpoch::<Test>::get(subnet), 3);
    });
}

#[test]
fn matrix_burn_maintenance_reserves_its_own_budget_without_queue_work() {
    for short in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = ready_matrix_slot();
            // These controls cannot admit or delay Matrix nodes.
            ChurnLimit::<Test>::insert(subnet, 0);
            SubnetNodeQueueEpochs::<Test>::insert(subnet, u32::MAX);
            let before_burn = matrix_budget()
                .saturating_add(Network::subnet_lifecycle_read_weight())
                .saturating_add(<() as WeightInfo>::pending_admitted_removal_scan(
                    <Test as Config>::MaxSubnetNodesUpperBound::get(),
                ));
            let complete = before_burn.saturating_add(Network::matrix_registration_burn_weight());
            let limit = if short {
                Weight::from_parts(complete.ref_time(), complete.proof_size() - 1)
            } else {
                complete
            };
            let mut meter = WeightMeter::with_limit(limit);
            assert!(Network::run_assigned_subnet_slot(&mut meter, epoch + 1, subnet).is_some());
            assert!(MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
            assert_eq!(
                NodeRegistrationsThisEpoch::<Test>::get(subnet),
                if short { 3 } else { 0 }
            );
            assert_eq!(meter.consumed(), if short { before_burn } else { complete });
            assert!(!SubnetNodeQueue::<Test>::contains_key(subnet));
            assert!(!PendingQueuedNodeRemovals::<Test>::contains_key(subnet));
        });
    }
}

#[test]
fn attestation_slot_opens_its_own_policy_and_preserves_the_previous_round() {
    new_test_ext().execute_with(|| {
        increase_epochs(50);
        let name = b"attestation-policy-slot".to_vec();
        build_activated_subnet(
            name.clone(),
            0,
            4,
            10_000 * PERCENTAGE_FACTOR_U128,
            100 * PERCENTAGE_FACTOR_U128,
        );
        let subnet = SubnetName::<Test>::get(name).unwrap();
        let epoch = SubnetsData::<Test>::get(subnet)
            .unwrap()
            .consensus_eligible_from_subnet_epoch
            .unwrap();
        set_block_to_subnet_slot_epoch(epoch, subnet);
        Network::elect_validator(subnet, epoch);
        let previous = SubnetElectedValidator::<Test>::get(subnet, epoch).unwrap();
        let base_reward = previous.policy.base_validator_reward + 1;
        BaseValidatorReward::<Test>::put(base_reward);
        SubnetMatrixVotingParameters::<Test>::mutate(subnet, |config| {
            config.validator_stake_weight_power = 0
        });
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        assert!(
            Network::run_assigned_subnet_slot(&mut WeightMeter::new(), epoch + 1, subnet).is_some()
        );
        let policy: AttestationPolicySnapshot =
            SubnetElectedValidator::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .policy;
        assert_eq!(
            policy,
            Network::attestation_policy_snapshot(subnet, epoch + 1)
        );
        assert_eq!(policy.base_validator_reward, base_reward);
        assert_eq!(
            SubnetElectedValidator::<Test>::get(subnet, epoch).unwrap(),
            previous
        );
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
    });
}

#[test]
fn matrix_policy_excludes_attestation_only_settings_and_encoded_fields() {
    new_test_ext().execute_with(|| {
        let subnet = 7;
        let epoch = 10;
        let matrix = Network::matrix_policy_snapshot(subnet);
        let attestation = Network::attestation_policy_snapshot(subnet, epoch);
        // Each of these fields belonged to the former combined policy but is unused by Matrix.
        BaseValidatorReward::<Test>::put(attestation.base_validator_reward + 1);
        ValidatorRewardK::<Test>::put(attestation.validator_reward_k + 1);
        ValidatorRewardMidpoint::<Test>::put(attestation.validator_reward_midpoint + 1);
        AttestorRewardExponent::<Test>::put(attestation.attestor_reward_exponent + 1);
        AttestorMinRewardFactor::<Test>::put(attestation.attestor_min_reward_factor + 1);
        BaseSlashPercentage::<Test>::put(attestation.base_slash_percentage + 1);
        MaxSlashAmount::<Test>::put(attestation.max_slash_amount + 1);
        StrongRejectionThreshold::<Test>::put(attestation.strong_rejection_threshold + 1);
        ValidatorAbsentSubnetReputationFactor::<Test>::put(
            attestation.validator_absent_subnet_reputation_factor + 1,
        );
        NotInConsensusSubnetReputationFactor::<Test>::put(
            attestation.not_in_consensus_subnet_reputation_factor + 1,
        );
        ConsensusValidatorIdentityAttestationPercentage::<Test>::put(
            attestation.validator_identity_attestation_percentage + 1,
        );
        ConsensusValidatorNodeCountDecay::<Test>::insert(subnet, 0);
        ConsensusValidatorStakeWeightPower::<Test>::insert(subnet, 0);
        QueueImmunityEpochs::<Test>::insert(subnet, attestation.queue_immunity_epochs + 1);
        ProbationRounds::<Test>::insert(subnet, attestation.probation_rounds + 1);
        SubnetReputationFactorSchedules::<Test>::mutate(subnet, |schedule| {
            schedule.current.non_attestor_decrease += 1;
            schedule.current.non_consensus_attestor_decrease += 1;
            schedule.current.validator_absent_decrease += 1;
            schedule.current.validator_non_consensus_decrease += 1;
        });
        assert_storage_noop!({
            assert_eq!(Network::matrix_policy_snapshot(subnet), matrix);
            assert_ne!(
                Network::attestation_policy_snapshot(subnet, epoch),
                attestation
            );
        });
        assert_eq!(matrix.encode().len(), 120);
        assert_eq!(attestation.encode().len(), 428);
    });
}

#[test]
fn shared_reward_split_uses_only_the_common_policy_percentages() {
    new_test_ext().execute_with(|| {
        let q = PERCENTAGE_FACTOR_U128;
        let matrix = MatrixPolicySnapshot {
            subnet_owner_percentage: q / 10,
            subnet_delegate_stake_rewards_percentage: q / 5,
            ..Default::default()
        };
        let attestation = AttestationPolicySnapshot {
            subnet_owner_percentage: matrix.subnet_owner_percentage,
            subnet_delegate_stake_rewards_percentage: matrix
                .subnet_delegate_stake_rewards_percentage,
            base_validator_reward: q,
            ..Default::default()
        };
        let (rewards, weight) = Network::calculate_rewards_with_policy(100 * q, q / 2, &matrix);
        assert_eq!(
            (rewards.clone(), weight),
            Network::calculate_rewards_with_policy(100 * q, q / 2, &attestation)
        );
        assert_eq!(rewards.overall_subnet_reward, 50 * q);
        assert_eq!(rewards.subnet_owner_reward, 5 * q);
        assert_eq!(rewards.delegate_stake_rewards, 9 * q);
        assert_eq!(rewards.subnet_node_rewards, 36 * q);
    });
}

#[test]
fn incomplete_matrix_budget_cannot_partially_settle_or_open() {
    for short_proof in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = ready_matrix_slot();
            let complete = matrix_budget();
            let limit = if short_proof {
                Weight::from_parts(complete.ref_time(), complete.proof_size() - 1)
            } else {
                Weight::from_parts(complete.ref_time() - 1, complete.proof_size())
            };
            let mut meter = WeightMeter::with_limit(limit);
            assert_storage_noop!(assert_eq!(
                Network::run_assigned_subnet_slot(&mut meter, epoch + 1, subnet),
                None
            ));
            assert!(meter.consumed().all_lte(limit));
            assert_eq!(
                ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
                Some(false)
            );
            assert!(!MatrixResults::<Test>::contains_key(subnet, epoch));
            assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        });
    }
}

#[test]
fn matrix_direct_opening_pays_only_for_opening_and_does_not_settle() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = ready_matrix_slot();
        let opening = Network::subnet_lifecycle_read_weight()
            .saturating_add(Network::matrix_round_open_weight());
        assert!(opening.ref_time() < matrix_budget().ref_time());
        let mut insufficient = WeightMeter::with_limit(Weight::from_parts(
            opening.ref_time() - 1,
            opening.proof_size(),
        ));
        assert_storage_noop!(Network::emission_operational_step(
            &mut insufficient,
            epoch + 1,
            subnet
        ));
        let mut exact = WeightMeter::with_limit(opening);
        Network::emission_operational_step(&mut exact, epoch + 1, subnet);
        assert_eq!(exact.consumed(), opening);
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        assert_eq!(
            ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
            Some(false)
        );
        assert!(!MatrixResults::<Test>::contains_key(subnet, epoch));
        assert!(!SubnetElectedValidator::<Test>::contains_key(
            subnet,
            epoch + 1
        ));
        assert_eq!(NodeRegistrationsThisEpoch::<Test>::get(subnet), 3);
    });
}

#[test]
fn missing_subnet_only_consumes_the_common_selector() {
    new_test_ext().execute_with(|| {
        let selector = Network::subnet_lifecycle_read_weight();
        let mut meter = WeightMeter::with_limit(selector);
        assert_storage_noop!(assert_eq!(
            Network::run_assigned_subnet_slot(&mut meter, 1, u32::MAX),
            Some(Weight::zero())
        ));
        assert_eq!(meter.consumed(), selector);
    });
}

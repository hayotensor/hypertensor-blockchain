use super::{mock::*, test_utils::*};
use crate::*;
use frame_support::{
    assert_noop, assert_ok, assert_storage_noop,
    weights::{Weight, WeightMeter},
};

const Q: u128 = PERCENTAGE_FACTOR_U128;

fn attestation_fixture() -> (u32, u32, u32, u32) {
    increase_epochs(50);
    let name = b"mechanism-gates".to_vec();
    build_activated_subnet(name.clone(), 0, 4, 10_000 * Q, 100 * Q);
    let subnet = SubnetName::<Test>::get(name).unwrap();
    let epoch = Network::get_current_subnet_epoch_as_u32(subnet);
    Network::elect_validator(subnet, epoch);
    let proposer = SubnetElectedValidator::<Test>::get(subnet, epoch)
        .unwrap()
        .validator_subnet_node_id;
    let attestor = if proposer == 1 { 2 } else { 1 };
    let hotkey = Network::get_subnet_node_associated_hotkey(subnet, proposer).unwrap();
    assert_ok!(Network::propose_attestation(
        RuntimeOrigin::signed(hotkey),
        subnet,
        (1..=4)
            .map(|subnet_node_id| SubnetNodeConsensusData {
                subnet_node_id,
                score: 1
            })
            .collect(),
        None,
        None,
        None,
        None,
    ));
    (subnet, epoch, proposer, attestor)
}

#[test]
fn matrix_rejects_attestation_even_with_round_evidence_and_pending_cleanup() {
    for direct in [false, true] {
        for quarantined in [false, true] {
            new_test_ext().execute_with(|| {
                let (subnet, _, proposer, attestor) = attestation_fixture();
                // Retain usable attestation evidence: a mechanism mismatch must be the guard.
                SubnetsData::<Test>::mutate(subnet, |s| {
                    s.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Matrix
                });
                if quarantined {
                    PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |ids| {
                        ids.try_insert(proposer).unwrap();
                        ids.try_insert(attestor).unwrap();
                    });
                }
                let proposer_hotkey =
                    Network::get_subnet_node_associated_hotkey(subnet, proposer).unwrap();
                let attestor_hotkey =
                    Network::get_subnet_node_associated_hotkey(subnet, attestor).unwrap();
                if direct {
                    assert_noop!(
                        Network::do_propose_attestation(
                            proposer_hotkey,
                            subnet,
                            vec![],
                            None,
                            None,
                            None,
                            None
                        ),
                        Error::<Test>::InvalidConsensusMechanism
                    );
                    assert_noop!(
                        Network::do_attest(attestor_hotkey, subnet, attestor, None),
                        Error::<Test>::InvalidConsensusMechanism
                    );
                } else {
                    assert_noop!(
                        Network::propose_attestation(
                            RuntimeOrigin::signed(proposer_hotkey),
                            subnet,
                            vec![],
                            None,
                            None,
                            None,
                            None
                        ),
                        Error::<Test>::InvalidConsensusMechanism
                    );
                    assert_noop!(
                        Network::attest(
                            RuntimeOrigin::signed(attestor_hotkey),
                            subnet,
                            attestor,
                            None
                        ),
                        Error::<Test>::InvalidConsensusMechanism
                    );
                }
            });
        }
    }
}

#[test]
fn missing_subnet_cannot_use_attestation_even_with_round_evidence() {
    new_test_ext().execute_with(|| {
        let (subnet, _, proposer, attestor) = attestation_fixture();
        let proposer_hotkey = Network::get_subnet_node_associated_hotkey(subnet, proposer).unwrap();
        let attestor_hotkey = Network::get_subnet_node_associated_hotkey(subnet, attestor).unwrap();
        SubnetsData::<Test>::remove(subnet);
        assert_noop!(
            Network::propose_attestation(
                RuntimeOrigin::signed(proposer_hotkey),
                subnet,
                vec![],
                None,
                None,
                None,
                None
            ),
            Error::<Test>::InvalidConsensusMechanism
        );
        assert_noop!(
            Network::attest(
                RuntimeOrigin::signed(attestor_hotkey),
                subnet,
                attestor,
                None
            ),
            Error::<Test>::InvalidConsensusMechanism
        );
    });
}

#[test]
fn attestation_rejects_matrix_submissions_without_mutation() {
    for direct in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch, proposer, _) = attestation_fixture();
            let hotkey = Network::get_subnet_node_associated_hotkey(subnet, proposer).unwrap();
            if direct {
                assert_noop!(
                    Network::do_commit_matrix_scores(
                        hotkey.clone(),
                        subnet,
                        epoch,
                        proposer,
                        Default::default()
                    ),
                    Error::<Test>::InvalidConsensusMechanism
                );
                assert_noop!(
                    Network::do_reveal_matrix_scores(
                        hotkey,
                        subnet,
                        epoch,
                        proposer,
                        MatrixScores::<Test>::default(),
                        [0; 32]
                    ),
                    Error::<Test>::InvalidConsensusMechanism
                );
            } else {
                assert_noop!(
                    Network::commit_matrix_scores(
                        RuntimeOrigin::signed(hotkey.clone()),
                        subnet,
                        epoch,
                        proposer,
                        Default::default()
                    ),
                    Error::<Test>::InvalidConsensusMechanism
                );
                assert_noop!(
                    Network::reveal_matrix_scores(
                        RuntimeOrigin::signed(hotkey),
                        subnet,
                        epoch,
                        proposer,
                        MatrixScores::<Test>::default(),
                        [0; 32]
                    ),
                    Error::<Test>::InvalidConsensusMechanism
                );
            }
        });
    }
}

#[test]
fn selected_attestation_mechanism_still_accepts_proposal_and_attestation() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch, _, attestor) = attestation_fixture();
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, attestor).unwrap();
        assert_ok!(Network::attest(
            RuntimeOrigin::signed(hotkey),
            subnet,
            attestor,
            None
        ));
        assert!(SubnetConsensusSubmission::<Test>::get(subnet, epoch).is_some());
    });
}

#[test]
fn owner_configuration_is_scoped_to_its_mechanism_through_calls_and_helpers() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        for direct in [false, true] {
            new_test_ext().execute_with(|| {
                let subnet = match mechanism {
                    ConsensusMechanism::Attestation => attestation_fixture().0,
                    ConsensusMechanism::Matrix => super::matrix::fixture().0,
                };
                let owner = SubnetOwner::<Test>::get(subnet).unwrap();
                let origin = RuntimeOrigin::signed(owner.clone());
                let reputation = MatrixReputation::default();
                let matrix_update = || {
                    if direct {
                        Network::do_owner_set_matrix_reputation(owner.clone(), subnet, reputation)
                    } else {
                        Network::owner_set_matrix_reputation(origin.clone(), subnet, reputation)
                    }
                };
                let decay_update = || {
                    if direct {
                        Network::do_owner_update_consensus_validator_node_count_decay(
                            origin.clone(),
                            subnet,
                            0,
                        )
                    } else {
                        Network::owner_update_consensus_validator_node_count_decay(
                            origin.clone(),
                            subnet,
                            0,
                        )
                    }
                };
                let power_update = || {
                    if direct {
                        Network::do_owner_update_consensus_validator_stake_weight_power(
                            origin.clone(),
                            subnet,
                            0,
                        )
                    } else {
                        Network::owner_update_consensus_validator_stake_weight_power(
                            origin.clone(),
                            subnet,
                            0,
                        )
                    }
                };
                if mechanism == ConsensusMechanism::Matrix {
                    assert_ok!(matrix_update());
                    assert_noop!(decay_update(), Error::<Test>::InvalidConsensusMechanism);
                    assert_noop!(power_update(), Error::<Test>::InvalidConsensusMechanism);
                } else {
                    assert_noop!(matrix_update(), Error::<Test>::InvalidConsensusMechanism);
                    assert_ok!(decay_update());
                    assert_ok!(power_update());
                }
                // Neither kind of owner can update collective-only algorithm settings or bounds.
                assert_noop!(
                    Network::set_matrix_config(origin.clone(), MatrixConfig::<Test>::get()),
                    sp_runtime::DispatchError::BadOrigin
                );
                assert_noop!(
                    Network::set_matrix_reputation_bounds(
                        origin,
                        MatrixReputationLimits::<Test>::get()
                    ),
                    sp_runtime::DispatchError::BadOrigin
                );
            });
        }
    }
}

#[test]
fn probation_configuration_applies_only_to_attestation() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        for direct in [false, true] {
            new_test_ext().execute_with(|| {
                let subnet = match mechanism {
                    ConsensusMechanism::Attestation => attestation_fixture().0,
                    ConsensusMechanism::Matrix => super::matrix::fixture().0,
                };
                let owner = SubnetOwner::<Test>::get(subnet).unwrap();
                let apply = || {
                    if direct {
                        Network::do_owner_update_probation_rounds(
                            RuntimeOrigin::signed(owner.clone()),
                            subnet,
                            MinProbationRounds::<Test>::get(),
                        )
                    } else {
                        Network::owner_update_probation_rounds(
                            RuntimeOrigin::signed(owner.clone()),
                            subnet,
                            MinProbationRounds::<Test>::get(),
                        )
                    }
                };
                if mechanism == ConsensusMechanism::Matrix {
                    assert_noop!(apply(), Error::<Test>::InvalidConsensusMechanism);
                } else {
                    assert_ok!(apply());
                }
            });
        }
    }
}

#[test]
fn matrix_rejects_every_attestation_penalty_and_mixed_updates_atomically() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        for direct in [false, true] {
            new_test_ext().execute_with(|| {
                let subnet = match mechanism {
                    ConsensusMechanism::Attestation => attestation_fixture().0,
                    ConsensusMechanism::Matrix => super::matrix::fixture().0,
                };
                let owner = SubnetOwner::<Test>::get(subnet).unwrap();
                let apply = |updates| {
                    if direct {
                        Network::do_owner_update_reputation_factors(
                            RuntimeOrigin::signed(owner.clone()),
                            subnet,
                            updates,
                        )
                    } else {
                        Network::owner_update_reputation_factors(
                            RuntimeOrigin::signed(owner.clone()),
                            subnet,
                            updates,
                        )
                    }
                };
                for field in 0..5 {
                    for mixed in [false, true] {
                        let mut updates = SubnetReputationFactorUpdates::default();
                        if mixed {
                            updates.absent_decrease = Some(MinNodeReputationFactor::<Test>::get());
                        }
                        match field {
                            0 => {
                                updates.non_attestor_decrease =
                                    Some(MinNodeReputationFactor::<Test>::get())
                            }
                            1 => {
                                updates.non_consensus_attestor_decrease =
                                    Some(MinNodeReputationFactor::<Test>::get())
                            }
                            2 => {
                                updates.validator_absent_decrease =
                                    Some(MinNodeReputationFactor::<Test>::get())
                            }
                            3 => {
                                updates.validator_non_consensus_decrease =
                                    Some(MinNodeReputationFactor::<Test>::get())
                            }
                            _ => {
                                updates.included_increase =
                                    Some(MinNodeReputationFactor::<Test>::get())
                            }
                        }
                        if mechanism == ConsensusMechanism::Matrix {
                            assert_noop!(apply(updates), Error::<Test>::InvalidConsensusMechanism);
                        } else {
                            assert_ok!(apply(updates));
                        }
                    }
                }
                // These factors affect service in both mechanisms and remain owner configurable.
                assert_ok!(apply(SubnetReputationFactorUpdates {
                    absent_decrease: Some(MinNodeReputationFactor::<Test>::get()),
                    below_min_weight_decrease: Some(MinNodeReputationFactor::<Test>::get()),
                    ..Default::default()
                }));
            });
        }
    }
}

#[test]
fn matrix_weight_policy_comes_from_collective_and_freezes_each_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = super::matrix::fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        let original = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let validator = original.node(1).unwrap().validator_id;
        assert_ok!(Network::handle_increase_account_validator_delegate_stake(
            &account(99),
            validator,
            300 * Q
        ));
        let before = Network::snapshot_consensus_voting_weights(
            subnet,
            &original.parameters,
            &original
                .nodes
                .iter()
                .map(|node| (node.id, node.validator_id))
                .collect(),
        );
        assert!(before.weights[&1] > before.weights[&2]);
        // Foreign owner-policy storage cannot influence a Matrix round or its effective read API.
        PendingConsensusValidatorStakeWeightPower::<Test>::insert(
            subnet,
            PendingU128Update {
                owner,
                value: 0,
                effective_subnet_epoch: epoch,
            },
        );
        ConsensusValidatorNodeCountDecay::<Test>::insert(subnet, 0);
        assert_eq!(
            Network::get_consensus_validator_stake_weight_power_for_epoch(subnet, epoch),
            Q
        );
        assert_eq!(
            Network::get_consensus_validator_node_count_decay_for_epoch(subnet, epoch),
            Q
        );
        let parameters = MatrixParameters {
            validator_stake_weight_power: 0,
            validator_node_count_decay: Q / 2,
            ..MatrixConfig::<Test>::get()
        };
        assert_ok!(Network::set_matrix_config(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            parameters
        ));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), original);
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(next.parameters, parameters);
        assert_eq!(next.parameters.validator_stake_weight_power, 0);
        assert_eq!(next.parameters.validator_node_count_decay, Q / 2);
        assert_eq!(next.stake.weights[&1], next.stake.weights[&2]);
        assert_ne!(before, next.stake);
        let info = Network::rpc_get_subnet_info(subnet).unwrap();
        assert_eq!(info.consensus_validator_stake_weight_power.0, 0);
        assert_eq!(info.consensus_validator_node_count_decay.0, Q / 2);
    });
}

#[test]
fn matrix_algorithm_updates_do_not_change_attestation_policy_or_rounds() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch, _, _) = attestation_fixture();
        let original = SubnetElectedValidator::<Test>::get(subnet, epoch).unwrap();
        let original_policy = Network::attestation_policy_snapshot(subnet, epoch + 1);
        let parameters = MatrixParameters {
            validator_node_count_decay: 0,
            validator_stake_weight_power: 0,
            ..MatrixConfig::<Test>::get()
        };
        assert_ok!(Network::set_matrix_config(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            parameters
        ));
        assert_eq!(
            SubnetElectedValidator::<Test>::get(subnet, epoch).unwrap(),
            original
        );
        assert_eq!(
            Network::attestation_policy_snapshot(subnet, epoch + 1),
            original_policy
        );
    });
}

#[test]
fn attestation_helpers_cannot_cancel_elect_or_slash_a_matrix_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = super::matrix::fixture();
        super::matrix::submit(subnet, epoch, &[1, 2, 3, 4]);
        assert_storage_noop!({
            Network::elect_validator(subnet, epoch);
            assert!(!Network::can_propose_or_attest_attestation(subnet));
            assert!(Network::attestor_subnet_epoch_data(subnet, System::block_number()).is_none());
            assert!(!Network::is_chosen_validator(subnet, 1, epoch));
            assert!(Network::precheck_subnet_consensus_submission(subnet, epoch)
                .0
                .is_none());
            Network::attestation_settlement_step(&mut WeightMeter::new(), epoch + 1, subnet);
            Network::slash_subnet_node(subnet, 1, 0, Q, Q, Q, Some(Q));
            Network::slash_subnet_node_for_round_with_policy(
                subnet,
                1,
                0,
                Q,
                Q,
                Q,
                Some(Q),
                Q,
                u128::MAX,
                100 * Q,
            );
        });
        assert!(!SubnetElectedValidator::<Test>::contains_key(subnet, epoch));
        assert_eq!(
            ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
            Some(false)
        );
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Accepted
        );
    });
}

#[test]
fn wrong_mechanism_helpers_ignore_even_retained_foreign_round_evidence() {
    new_test_ext().execute_with(|| {
        let (attestation, attestation_epoch, _, _) = attestation_fixture();
        let (submission, _) =
            Network::precheck_subnet_consensus_submission(attestation, attestation_epoch);
        let submission = submission.unwrap();
        let (matrix, epoch) = super::matrix::fixture();
        let round = MatrixRounds::<Test>::get(matrix, epoch).unwrap();
        MatrixRounds::<Test>::insert(attestation, attestation_epoch, &round);
        SubnetElectedValidator::<Test>::insert(
            matrix,
            epoch,
            SubnetElectedValidator::<Test>::get(attestation, attestation_epoch).unwrap(),
        );
        let (rewards, _) = Network::calculate_rewards_with_policy(10 * Q, Q, &submission.policy);
        assert_storage_noop!({
            assert!(Network::rpc_get_consensus_round(matrix, epoch)
                .unwrap()
                .is_none());
            let status = Network::rpc_get_subnet_epoch_status(matrix).unwrap();
            assert!(status.elected_validator_subnet_node_id.is_none());
            assert!(!status.proposal_submitted);
            Network::open_matrix_round(attestation, attestation_epoch + 1);
            Network::settle_matrix_round(attestation, attestation_epoch + 1);
            Network::distribute_rewards_for_round(
                &mut WeightMeter::new(),
                matrix,
                epoch + 1,
                epoch,
                submission,
                rewards,
            );
            assert!(!Network::is_chosen_validator(matrix, 1, epoch));
            Network::precheck_subnet_consensus_submission(matrix, epoch);
        });
        assert_eq!(
            ConsensusRoundSettlementStatus::<Test>::get(matrix, epoch),
            Some(false)
        );
    });
}

#[test]
fn consensus_entry_points_ignore_removed_subnets_without_mutation() {
    for matrix in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = if matrix {
                super::matrix::fixture()
            } else {
                let (subnet, epoch, _, _) = attestation_fixture();
                (subnet, epoch)
            };
            SubnetsData::<Test>::remove(subnet);
            assert_storage_noop!({
                assert_eq!(Network::can_subnet_be_active(subnet), (false, None));
                Network::elect_validator(subnet, epoch + 1);
                Network::open_matrix_round(subnet, epoch + 1);
                Network::settle_matrix_round(subnet, epoch + 1);
                Network::attestation_settlement_step(&mut WeightMeter::new(), epoch + 1, subnet);
                Network::emission_operational_step(&mut WeightMeter::new(), epoch + 1, subnet);
                assert!(Network::precheck_subnet_consensus_submission(subnet, epoch)
                    .0
                    .is_none());
                assert!(!Network::can_propose_or_attest_attestation(subnet));
            });
        });
    }
}

#[test]
fn direct_operational_entry_reserves_matrix_work_before_opening_a_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = super::matrix::fixture();
        // This budget can open an Attestation election, but cannot pay for Matrix work.
        let budget = Weight::from_parts(50_000_000_000, 1024 * 1024);
        assert!(Network::attestation_election_weight(4).all_lte(budget));
        let mut insufficient = WeightMeter::with_limit(budget);
        assert_storage_noop!(Network::emission_operational_step(
            &mut insufficient,
            epoch + 1,
            subnet
        ));
        Network::emission_operational_step(&mut WeightMeter::new(), epoch + 1, subnet);
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        assert!(!SubnetElectedValidator::<Test>::contains_key(
            subnet,
            epoch + 1
        ));
    });
}

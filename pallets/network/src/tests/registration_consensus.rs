use super::{mock::*, test_utils::*};
use crate::*;
use codec::{Decode, Encode};
use frame_support::{assert_noop, assert_ok, traits::Currency};

fn data(mechanism: ConsensusMechanism) -> RegistrationSubnetData<Test> {
    let mut data = default_registration_subnet_data(
        0,
        MaxAttestationSubnetNodes::<Test>::get(),
        b"selection".to_vec(),
        0,
        MinSubnetNodes::<Test>::get(),
    );
    data.consensus_mechanism = mechanism;
    data
}

#[test]
fn registration_persists_explicit_choice_through_call_and_helper() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        for direct in [false, true] {
            new_test_ext().execute_with(|| {
                increase_epochs(50);
                RequireSubnetRegistrationWhitelist::<Test>::put(false);
                let owner = account(777);
                drop(Balances::deposit_creating(
                    &owner,
                    1_000_000 * PERCENTAGE_FACTOR_U128,
                ));
                let input = data(mechanism);
                let id = TotalSubnetUids::<Test>::get() + 1;
                if direct {
                    assert_ok!(Network::do_register_subnet(owner.clone(), u128::MAX, input));
                } else {
                    assert_ok!(Network::register_subnet(
                        RuntimeOrigin::signed(owner.clone()),
                        u128::MAX,
                        input
                    ));
                }
                let subnet = SubnetsData::<Test>::get(id).unwrap();
                assert_eq!(subnet.consensus_mechanism, mechanism);
                assert_eq!(subnet.state, SubnetState::Registered);
                assert_eq!(SubnetOwner::<Test>::get(id), Some(owner));
                assert!(!MatrixRounds::<Test>::contains_key(id, 0));
                assert_eq!(
                    MatrixConfig::<Test>::get().accuracy_weight,
                    PERCENTAGE_FACTOR_U128 / 2
                );
            });
        }
    }
}

#[test]
fn invalid_matrix_registration_has_no_storage_or_balance_effects() {
    for direct in [false, true] {
        for invalid_epoch in [false, true] {
            new_test_ext().execute_with(|| {
                increase_epochs(50);
                RequireSubnetRegistrationWhitelist::<Test>::put(false);
                let owner = account(777);
                drop(Balances::deposit_creating(
                    &owner,
                    1_000_000 * PERCENTAGE_FACTOR_U128,
                ));
                let input = data(ConsensusMechanism::Matrix);
                let old_epoch = NetworkEpochLength::get();
                let error = if invalid_epoch {
                    NetworkEpochLength::set(1);
                    Error::<Test>::InvalidMatrixEpochLength
                } else {
                    MinSubnetNodes::<Test>::put(MaxMatrixSubnetNodes::<Test>::get() + 1);
                    Error::<Test>::MaxSubnetNodes
                };
                // assert_noop compares all storage, including balances, treasury, IDs and slots.
                if direct {
                    assert_noop!(Network::do_register_subnet(owner, u128::MAX, input), error);
                } else {
                    assert_noop!(
                        Network::register_subnet(RuntimeOrigin::signed(owner), u128::MAX, input),
                        error
                    );
                }
                NetworkEpochLength::set(old_epoch);
            });
        }
    }
}

#[test]
fn matrix_registration_requires_three_node_slots_without_an_identity_minimum() {
    for slots in [0, 1, 2, 3] {
        new_test_ext().execute_with(|| {
            increase_epochs(50);
            RequireSubnetRegistrationWhitelist::<Test>::put(false);
            let owner = account(777);
            drop(Balances::deposit_creating(
                &owner,
                1_000_000 * PERCENTAGE_FACTOR_U128,
            ));
            let mut input = data(ConsensusMechanism::Matrix);
            input.initial_validators = BTreeMap::from([(1, slots)]);
            if slots < 3 {
                assert_noop!(
                    Network::register_subnet(RuntimeOrigin::signed(owner), u128::MAX, input),
                    Error::<Test>::InvalidSubnetRegistrationInitialColdkeys
                );
            } else {
                assert_ok!(Network::register_subnet(
                    RuntimeOrigin::signed(owner),
                    u128::MAX,
                    input
                ));
            }
        });
    }
}

#[test]
fn registration_scale_requires_a_valid_mechanism() {
    new_test_ext().execute_with(|| {
        let input = data(ConsensusMechanism::Matrix);
        let mut encoded = input.encode();
        assert_eq!(
            RegistrationSubnetData::<Test>::decode(&mut &encoded[..]).unwrap(),
            input
        );
        assert_eq!(encoded.pop(), Some(1));
        assert!(RegistrationSubnetData::<Test>::decode(&mut &encoded[..]).is_err());
        encoded.push(2);
        assert!(RegistrationSubnetData::<Test>::decode(&mut &encoded[..]).is_err());
    });
}

fn node_limit_fixture(mechanism: ConsensusMechanism) -> u32 {
    if TotalSubnetUids::<Test>::get() == 0 {
        increase_epochs(50);
    }
    let name = format!("node-limit-fixture-{}", TotalSubnetUids::<Test>::get() + 1).into_bytes();
    let mut input = default_registration_subnet_data(
        get_subnet_id_key_offset(TotalSubnetUids::<Test>::get() + 1),
        MaxAttestationSubnetNodes::<Test>::get(),
        name.clone(),
        0,
        3,
    );
    input.consensus_mechanism = mechanism;
    input.initial_validators.insert(1, 16);
    build_registered_subnet(
        name.clone(),
        0,
        3,
        10_000 * PERCENTAGE_FACTOR_U128,
        100 * PERCENTAGE_FACTOR_U128,
        true,
        Some(input),
    );
    SubnetName::<Test>::get(name).unwrap()
}

fn register_extra_node(subnet: u32) -> frame_support::dispatch::DispatchResult {
    let coldkey = ValidatorColdkey::<Test>::get(1).unwrap();
    drop(Balances::deposit_creating(
        &coldkey,
        10_000 * PERCENTAGE_FACTOR_U128,
    ));
    try_register_extra_node(subnet)
}

fn try_register_extra_node(subnet: u32) -> frame_support::dispatch::DispatchResult {
    let coldkey = ValidatorColdkey::<Test>::get(1).unwrap();
    Network::register_subnet_node(
        RuntimeOrigin::signed(coldkey),
        1,
        subnet,
        None,
        None,
        None,
        None,
        SubnetMinStakeBalance::<Test>::get(subnet),
        None,
        None,
        u128::MAX,
    )
}

fn set_selected_capacity(mechanism: ConsensusMechanism, cap: u32) {
    let (attestation, matrix) = match mechanism {
        ConsensusMechanism::Attestation => (cap, 3),
        ConsensusMechanism::Matrix => (3, cap),
    };
    assert_ok!(Network::set_subnet_node_limits(
        RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
        3,
        attestation,
        matrix,
    ));
}

#[test]
fn bootstrap_registration_uses_only_its_consensus_capacity() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        new_test_ext().execute_with(|| {
            let subnet = node_limit_fixture(mechanism);
            set_selected_capacity(mechanism, 5);
            if mechanism == ConsensusMechanism::Matrix {
                MaxRegisteredNodes::<Test>::insert(subnet, 0);
            }
            for expected in [4, 5] {
                assert_ok!(register_extra_node(subnet));
                assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), expected);
                assert_eq!(
                    SubnetNodesData::<Test>::get(subnet, expected)
                        .classification
                        .node_class,
                    SubnetNodeClass::Active
                );
                assert_eq!(
                    SubnetNodeElectionSlots::<Test>::get(subnet).contains(&expected),
                    mechanism == ConsensusMechanism::Attestation
                );
                assert!(SubnetNodeQueue::<Test>::get(subnet).is_empty());
                assert!(!QueuedSubnetNodesData::<Test>::contains_key(
                    subnet, expected
                ));
            }
            // Fund before assert_noop so the rejected dispatch itself must be atomic.
            let coldkey = ValidatorColdkey::<Test>::get(1).unwrap();
            assert_noop!(
                Network::register_subnet_node(
                    RuntimeOrigin::signed(coldkey),
                    1,
                    subnet,
                    None,
                    None,
                    None,
                    None,
                    SubnetMinStakeBalance::<Test>::get(subnet),
                    None,
                    None,
                    u128::MAX,
                ),
                Error::<Test>::MaxSubnetNodes
            );
            assert_eq!(
                SubnetsData::<Test>::get(subnet)
                    .unwrap()
                    .consensus_mechanism,
                mechanism
            );
        });
    }
}

#[test]
fn active_admission_obeys_each_mechanism_capacity_and_reopens_when_raised() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        new_test_ext().execute_with(|| {
            let subnet = node_limit_fixture(mechanism);
            let owner = SubnetOwner::<Test>::get(subnet).unwrap();
            let registration = SubnetRegistrationEpoch::<Test>::get(subnet).unwrap();
            System::set_block_number(
                (registration + MinSubnetRegistrationEpochs::<Test>::get()) * EpochLength::get(),
            );
            assert_ok!(Network::activate_subnet(
                RuntimeOrigin::signed(owner),
                subnet
            ));
            set_selected_capacity(mechanism, 5);
            if mechanism == ConsensusMechanism::Matrix {
                for expected in [4, 5] {
                    assert_ok!(register_extra_node(subnet));
                    assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), expected);
                    assert_eq!(
                        SubnetNodesData::<Test>::get(subnet, expected)
                            .classification
                            .node_class,
                        SubnetNodeClass::Active
                    );
                }
                assert_noop!(
                    try_register_extra_node(subnet),
                    Error::<Test>::MatrixPreviousEpochWeightsUnavailable
                );
                set_selected_capacity(mechanism, 6);
                assert_ok!(register_extra_node(subnet));
                assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 6);
                assert!(SubnetNodeQueue::<Test>::get(subnet).is_empty());
                assert_eq!(
                    QueuedSubnetNodesData::<Test>::iter_prefix(subnet).count(),
                    0
                );
                return;
            }
            for _ in 0..3 {
                assert_ok!(register_extra_node(subnet));
            }
            assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 3);
            assert_eq!(SubnetNodeQueue::<Test>::get(subnet).len(), 3);
            ChurnLimit::<Test>::insert(subnet, 3);
            ChurnLimitMultiplier::<Test>::insert(subnet, 1);
            let epoch = Network::get_current_subnet_epoch_as_u32(subnet)
                + SubnetNodeQueueEpochs::<Test>::get(subnet)
                + 2;
            set_block_to_subnet_slot_epoch(epoch, subnet);
            Network::handle_registration_queue(
                &mut frame_support::weights::WeightMeter::new(),
                subnet,
                epoch,
            );
            assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 5);
            assert_eq!(SubnetNodeQueue::<Test>::get(subnet).len(), 1);
            Network::handle_registration_queue(
                &mut frame_support::weights::WeightMeter::new(),
                subnet,
                epoch,
            );
            assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 5);
            set_selected_capacity(mechanism, 6);
            Network::handle_registration_queue(
                &mut frame_support::weights::WeightMeter::new(),
                subnet,
                epoch,
            );
            assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 6);
            assert!(SubnetNodeQueue::<Test>::get(subnet).is_empty());
        });
    }
}

#[test]
fn shared_minimum_controls_registration_and_activation_for_both_mechanisms() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        new_test_ext().execute_with(|| {
            let subnet = node_limit_fixture(mechanism);
            assert_eq!(MinSubnetNodes::<Test>::get(), 3);
            assert!(Network::can_subnet_be_active(subnet).0);
            assert_ok!(Network::set_subnet_node_limits(
                RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                4,
                256,
                64,
            ));
            assert_eq!(
                Network::can_subnet_be_active(subnet),
                (false, Some(SubnetRemovalReason::MinSubnetNodes))
            );
            let mut input = data(mechanism);
            input.name = b"too-few-initial-nodes".to_vec().try_into().unwrap();
            input.initial_validators = BTreeMap::from([(1, 1), (2, 1), (3, 1)]);
            let owner = account(777);
            drop(Balances::deposit_creating(
                &owner,
                1_000_000 * PERCENTAGE_FACTOR_U128,
            ));
            RequireSubnetRegistrationWhitelist::<Test>::put(false);
            assert_noop!(
                Network::register_subnet(RuntimeOrigin::signed(owner), u128::MAX, input),
                Error::<Test>::InvalidSubnetRegistrationInitialColdkeys
            );
        });
    }
}

#[test]
fn simultaneous_subnets_enforce_different_caps_at_registration_and_admission() {
    for (attestation_cap, matrix_cap) in [(4, 6), (6, 4)] {
        for active in [false, true] {
            new_test_ext().execute_with(|| {
                let attestation = node_limit_fixture(ConsensusMechanism::Attestation);
                let matrix = node_limit_fixture(ConsensusMechanism::Matrix);
                assert_ok!(Network::set_subnet_node_limits(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    3,
                    attestation_cap,
                    matrix_cap,
                ));
                if active {
                    let registration = SubnetRegistrationEpoch::<Test>::get(matrix).unwrap();
                    System::set_block_number(
                        (registration + MinSubnetRegistrationEpochs::<Test>::get())
                            * EpochLength::get(),
                    );
                    for subnet in [attestation, matrix] {
                        assert_ok!(Network::activate_subnet(
                            RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
                            subnet
                        ));
                    }
                }
                for (subnet, cap) in [(attestation, attestation_cap), (matrix, matrix_cap)] {
                    for _ in 3..cap {
                        assert_ok!(register_extra_node(subnet));
                    }
                    if active && subnet == attestation {
                        assert_ok!(register_extra_node(subnet)); // One extra stays queued at capacity.
                        ChurnLimit::<Test>::insert(subnet, cap);
                        ChurnLimitMultiplier::<Test>::insert(subnet, 1);
                        let epoch = Network::get_current_subnet_epoch_as_u32(subnet)
                            + SubnetNodeQueueEpochs::<Test>::get(subnet)
                            + 2;
                        set_block_to_subnet_slot_epoch(epoch, subnet);
                        Network::handle_registration_queue(
                            &mut frame_support::weights::WeightMeter::new(),
                            subnet,
                            epoch,
                        );
                        assert_eq!(SubnetNodeQueue::<Test>::get(subnet).len(), 1);
                        let queued = SubnetNodeQueue::<Test>::get(subnet)[0].clone();
                        frame_support::assert_storage_noop!(assert!(
                            !Network::do_admit_subnet_node(
                                &mut frame_support::weights::WeightMeter::new(),
                                subnet,
                                SubnetState::Active,
                                queued.clone(),
                                epoch,
                                true
                            )
                        ));
                        assert_noop!(
                            Network::perform_admit_subnet_node(
                                subnet,
                                SubnetState::Active,
                                queued,
                                epoch
                            ),
                            Error::<Test>::MaxSubnetNodes
                        );
                    } else {
                        assert!(SubnetNodeQueue::<Test>::get(subnet).is_empty());
                        let mut candidate = SubnetNodesData::<Test>::get(subnet, 1);
                        candidate.id = cap + 1;
                        frame_support::assert_storage_noop!(assert!(
                            !Network::do_admit_subnet_node(
                                &mut frame_support::weights::WeightMeter::new(),
                                subnet,
                                SubnetState::Registered,
                                candidate,
                                100,
                                false
                            )
                        ));
                        let coldkey = ValidatorColdkey::<Test>::get(1).unwrap();
                        assert_noop!(
                            Network::register_subnet_node(
                                RuntimeOrigin::signed(coldkey),
                                1,
                                subnet,
                                None,
                                None,
                                None,
                                None,
                                SubnetMinStakeBalance::<Test>::get(subnet),
                                None,
                                None,
                                u128::MAX
                            ),
                            if active && subnet == matrix {
                                Error::<Test>::MatrixPreviousEpochWeightsUnavailable
                            } else {
                                Error::<Test>::MaxSubnetNodes
                            }
                        );
                    }
                    assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), cap);
                }
                assert_eq!(
                    TotalAdmittedSubnetNodes::<Test>::get(attestation),
                    attestation_cap
                );
                assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(matrix), matrix_cap);
            });
        }
    }
}

#[test]
fn attestation_activation_counts_actual_eligible_identities_while_matrix_counts_nodes() {
    const Q: u128 = PERCENTAGE_FACTOR_U128;
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        new_test_ext().execute_with(|| {
            increase_epochs(50);
            RequireSubnetRegistrationWhitelist::<Test>::put(false);
            let mut validators = Vec::new();
            for key in [777, 779, 781] {
                drop(Balances::deposit_creating(&account(key), 1_000_000 * Q));
                assert_ok!(Network::register_validator(
                    RuntimeOrigin::signed(account(key)),
                    account(key + 1),
                    0,
                    None,
                    None
                ));
                validators.push(ColdkeyValidatorId::<Test>::get(account(key)).unwrap());
            }
            let mut input = data(mechanism);
            input.initial_validators = validators.iter().map(|id| (*id, 3)).collect();
            assert_ok!(Network::register_subnet(
                RuntimeOrigin::signed(account(777)),
                u128::MAX,
                input
            ));
            let subnet = TotalSubnetUids::<Test>::get();
            assert_ok!(Network::add_subnet_delegate_stake(
                RuntimeOrigin::signed(account(777)),
                subnet,
                100 * Q,
                1
            ));
            let registration = SubnetRegistrationEpoch::<Test>::get(subnet).unwrap();
            System::set_block_number(
                (registration + MinSubnetRegistrationEpochs::<Test>::get()) * EpochLength::get(),
            );
            let register = |index: usize| {
                Network::register_subnet_node(
                    RuntimeOrigin::signed(account(777 + 2 * index as u32)),
                    validators[index],
                    subnet,
                    None,
                    None,
                    None,
                    None,
                    100 * Q,
                    None,
                    None,
                    u128::MAX,
                )
            };
            for _ in 0..3 {
                assert_ok!(register(0));
            }
            if mechanism == ConsensusMechanism::Attestation {
                for identities in 1..=2 {
                    assert_eq!(
                        Network::can_subnet_be_active(subnet),
                        (false, Some(SubnetRemovalReason::MinValidatorIdentities))
                    );
                    assert_noop!(
                        Network::activate_subnet(RuntimeOrigin::signed(account(777)), subnet),
                        Error::<Test>::SubnetActivationConditionsNotMetYet
                    );
                    assert_ok!(register(identities));
                }
                let third_identity_node = 5;
                PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |ids| {
                    ids.try_insert(third_identity_node).unwrap();
                });
                assert_noop!(
                    Network::activate_subnet(RuntimeOrigin::signed(account(777)), subnet),
                    Error::<Test>::SubnetActivationConditionsNotMetYet
                );
                PendingAdmittedNodeRemovals::<Test>::remove(subnet);
            }
            assert_ok!(Network::activate_subnet(
                RuntimeOrigin::signed(account(777)),
                subnet
            ));
            assert_eq!(
                SubnetsData::<Test>::get(subnet).unwrap().state,
                SubnetState::Active
            );
            assert_eq!(
                SubnetsData::<Test>::get(subnet)
                    .unwrap()
                    .consensus_mechanism,
                mechanism
            );
        });
    }
}

#[test]
fn attestation_identity_shortfall_cannot_activate_during_enactment() {
    new_test_ext().execute_with(|| {
        let subnet = node_limit_fixture(ConsensusMechanism::Attestation);
        for node in 1..=3 {
            SubnetNodeValidatorId::<Test>::insert(subnet, node, 1);
        }
        let registration = SubnetRegistrationEpoch::<Test>::get(subnet).unwrap();
        System::set_block_number(
            (registration + SubnetRegistrationEpochs::<Test>::get() + 1) * EpochLength::get(),
        );
        assert_ok!(Network::activate_subnet(
            RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
            subnet
        ));
        assert!(!SubnetsData::<Test>::contains_key(subnet));
        assert!(network_events().iter().any(|event| matches!(
            event,
            Event::SubnetDeactivated {
                reason: SubnetRemovalReason::MinValidatorIdentities,
                ..
            }
        )));
    });
}

#[test]
fn higher_node_minimum_does_not_raise_the_attestation_identity_quorum() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        for identities in [2, 3] {
            new_test_ext().execute_with(|| {
                increase_epochs(50);
                RequireSubnetRegistrationWhitelist::<Test>::put(false);
                assert_ok!(Network::set_subnet_node_limits(
                    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
                    4,
                    8,
                    8
                ));
                let mut input = data(mechanism);
                input.initial_validators = if identities == 3 {
                    BTreeMap::from([(1, 2), (2, 1), (3, 1)])
                } else {
                    BTreeMap::from([(1, 2), (2, 2)])
                };
                drop(Balances::deposit_creating(
                    &account(777),
                    1_000_000 * PERCENTAGE_FACTOR_U128,
                ));
                if mechanism == ConsensusMechanism::Attestation && identities == 2 {
                    assert_noop!(
                        Network::register_subnet(
                            RuntimeOrigin::signed(account(777)),
                            u128::MAX,
                            input
                        ),
                        Error::<Test>::InvalidSubnetRegistrationInitialColdkeys
                    );
                } else {
                    assert_ok!(Network::register_subnet(
                        RuntimeOrigin::signed(account(777)),
                        u128::MAX,
                        input
                    ));
                }
            });
        }
    }
}

#[test]
fn admission_helpers_require_the_actual_subnet_lifecycle() {
    for mechanism in [ConsensusMechanism::Attestation, ConsensusMechanism::Matrix] {
        new_test_ext().execute_with(|| {
            let subnet = node_limit_fixture(mechanism);
            let mut node = SubnetNodesData::<Test>::get(subnet, 1);
            node.classification.node_class = SubnetNodeClass::Queued;
            frame_support::assert_storage_noop!({
                assert!(!Network::do_admit_subnet_node(
                    &mut frame_support::weights::WeightMeter::new(),
                    subnet,
                    SubnetState::Active,
                    node.clone(),
                    100,
                    true
                ));
                Network::handle_registration_queue(
                    &mut frame_support::weights::WeightMeter::new(),
                    subnet,
                    100,
                );
            });
            SubnetsData::<Test>::remove(subnet);
            frame_support::assert_storage_noop!({
                assert!(!Network::do_admit_subnet_node(
                    &mut frame_support::weights::WeightMeter::new(),
                    subnet,
                    SubnetState::Registered,
                    node,
                    100,
                    false
                ));
                Network::handle_registration_queue(
                    &mut frame_support::weights::WeightMeter::new(),
                    subnet,
                    100,
                );
            });
        });
    }
}

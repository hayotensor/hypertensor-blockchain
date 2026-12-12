use super::{mock::*, test_utils::*};
use crate::{consensus::matrix::math, *};
use codec::Encode;
use frame_support::{
    assert_noop, assert_ok,
    traits::{Currency, Get, Hooks},
    weights::Weight,
};
use sp_runtime::traits::{BlakeTwo256, Hash};

const Q: u128 = PERCENTAGE_FACTOR_U128;
type TestMatrixRound = MatrixRound<<Test as frame_system::Config>::Hash>;

fn cutoffs(gain: u128, loss: u128) -> math::ReputationThresholds {
    math::ReputationThresholds { gain, loss }
}

#[test]
fn commitment_matches_independently_encoded_scale_test_vector() {
    // Independently encoded with little-endian integers, SCALE vector lengths,
    // fixed-size tag/salt, and Python hashlib.blake2b(digest_size=32).
    let round = pure_round(3);
    assert_eq!(
        format!("{:x}", round.roster_hash),
        "573f429f0bc8f1b5a8a4cf7b5f5eb0c6dd00d2eefd01221efe7462c68db98ce9"
    );
    let scores: MatrixScores<Test> = vec![
        SubnetNodeConsensusData {
            subnet_node_id: 2,
            score: 5,
        },
        SubnetNodeConsensusData {
            subnet_node_id: 3,
            score: 10,
        },
    ]
    .try_into()
    .unwrap();
    let hash = Network::matrix_commitment(7, 11, 1, &round, &scores, &[0x42; 32]);
    assert_eq!(
        format!("{hash:x}"),
        "8dc18f2d3e8cc8ee7b0519c1a652ce69aab04c537420031f4d1bf8203b859c44"
    );
}

fn pure_round(count: u32) -> TestMatrixRound {
    let nodes: Vec<_> = (1..=count)
        .map(|id| MatrixNode {
            id,
            validator_id: id,
        })
        .collect();
    MatrixRound {
        reputation: MatrixReputation::default(),
        voting: MatrixVotingParameters::default(),
        start_block: 0,
        reveal_block: 5,
        end_block: 10,
        roster_hash: BlakeTwo256::hash_of(&nodes),
        nodes,
        immune_nodes: BTreeSet::new(),
        stake: ConsensusAttestorWeightSnapshot {
            weights: (1..=count).map(|id| (id, 1)).collect(),
            total_weight: count as u128,
        },
        policy: MatrixPolicySnapshot::default(),
        parameters: MatrixParameters {
            accuracy_weight: Q / 2,
            ..DefaultMatrixConfig::<Test>::get()
        },
    }
}

#[test]
fn matrix_snapshot_encoding_omits_the_duplicate_identity_map() {
    // Captured from the pre-change pure_round fixtures, including SCALE length boundaries.
    for (n, baseline_bytes) in [(3, 452), (63, 2612), (64, 2651), (128, 4955)] {
        let round = pure_round(n);
        let encoded = round.encode();
        let removed_bytes = 8 * n as usize + codec::Compact(n).encoded_size();
        assert_eq!(encoded.len(), baseline_bytes - removed_bytes);
        assert_eq!(
            <TestMatrixRound as codec::Decode>::decode(&mut &encoded[..]).unwrap(),
            round
        );
        assert_eq!(round.roster_hash, BlakeTwo256::hash_of(&round.nodes));
        println!("matrix_snapshot_bytes,{n},{}", encoded.len());
    }
}

fn scores(entries: &[(u32, u128)]) -> MatrixScores<Test> {
    entries
        .iter()
        .map(|&(subnet_node_id, score)| SubnetNodeConsensusData {
            subnet_node_id,
            score,
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

fn normalized(entries: &[(u32, u128)]) -> MatrixScores<Test> {
    let values: Vec<_> = entries
        .iter()
        .map(|(id, value)| (*id, U256::from(*value)))
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .collect();
    let shares = math::normalize(&values);
    values
        .into_iter()
        .zip(shares)
        .map(|((subnet_node_id, _), score)| SubnetNodeConsensusData {
            subnet_node_id,
            score,
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

fn uniform(round: &TestMatrixRound) -> BTreeMap<u32, MatrixScores<Test>> {
    round
        .nodes
        .iter()
        .map(|node| {
            let id = node.id;
            (
                id,
                normalized(
                    &round
                        .nodes
                        .iter()
                        .filter(|n| n.id != id)
                        .map(|n| (n.id, 1))
                        .collect::<Vec<_>>(),
                ),
            )
        })
        .collect()
}

pub(super) fn fixture() -> (u32, u32) {
    fixture_with_nodes(4)
}

fn mature_fixture() -> (u32, u32) {
    let (subnet, first_epoch) = fixture();
    let epoch = first_epoch + SubnetMatrixNodeImmunityEpochs::<Test>::get(subnet);
    set_block_to_subnet_slot_epoch(epoch, subnet);
    Network::open_matrix_round(subnet, epoch);
    assert!(MatrixRounds::<Test>::get(subnet, epoch)
        .unwrap()
        .immune_nodes
        .is_empty());
    FinalSubnetEmissionWeights::<Test>::insert(
        epoch + 1,
        FinalSubnetEmissionWeights::<Test>::get(first_epoch + 1),
    );
    (subnet, epoch)
}

fn fixture_with_nodes(count: u32) -> (u32, u32) {
    increase_epochs(50);
    let name = b"matrix-fixture".to_vec();
    let mut data = default_registration_subnet_data(
        get_subnet_id_key_offset(TotalSubnetUids::<Test>::get() + 1),
        MaxAttestationSubnetNodes::<Test>::get(),
        name.clone(),
        0,
        count,
    );
    data.consensus_mechanism = ConsensusMechanism::Matrix;
    build_registered_subnet(
        name.clone(),
        0,
        count,
        10_000 * Q,
        100 * Q,
        true,
        Some(data),
    );
    let subnet = SubnetName::<Test>::get(name).unwrap();
    let owner = SubnetOwner::<Test>::get(subnet).unwrap();
    assert_eq!(
        SubnetsData::<Test>::get(subnet)
            .unwrap()
            .consensus_mechanism,
        ConsensusMechanism::Matrix
    );
    let registration = SubnetRegistrationEpoch::<Test>::get(subnet).unwrap();
    System::set_block_number(
        (registration + MinSubnetRegistrationEpochs::<Test>::get()) * EpochLength::get(),
    );
    assert_ok!(Network::activate_subnet(
        RuntimeOrigin::signed(owner),
        subnet
    ));
    for node in 1..=count {
        let validator = SubnetNodeValidatorId::<Test>::get(subnet, node).unwrap();
        assert_ok!(Network::handle_increase_account_validator_delegate_stake(
            &account(99),
            validator,
            100 * Q
        ));
    }
    let epoch = SubnetsData::<Test>::get(subnet)
        .unwrap()
        .consensus_eligible_from_subnet_epoch
        .unwrap();
    set_block_to_subnet_slot_epoch(epoch, subnet);
    let consumed = Network::on_initialize(System::block_number());
    assert!(consumed.all_lte(MaximumHooksWeight::get()));
    assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
    assert!(!SubnetElectedValidator::<Test>::contains_key(subnet, epoch));
    assert!(!SubnetNodeElectionSlots::<Test>::contains_key(subnet));
    assert_eq!(
        NodeElectionSlotIndex::<Test>::iter_prefix(subnet).count(),
        0
    );
    assert!(!TotalSubnetElectableNodes::<Test>::contains_key(subnet));
    FinalSubnetEmissionWeights::<Test>::insert(
        epoch + 1,
        DistributionData {
            subnets_emissions: 10 * Q,
            subnet_weights: BTreeMap::from([(subnet, Q)]),
        },
    );
    (subnet, epoch)
}

#[test]
fn matrix_health_and_removal_use_admitted_membership_without_election_entries() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        // An independent Attestation candidate set must survive Matrix node/subnet removal.
        let attestation = subnet + 1;
        SubnetsData::<Test>::insert(
            attestation,
            SubnetData {
                consensus_mechanism: ConsensusMechanism::Attestation,
                state: SubnetState::Registered,
                ..Default::default()
            },
        );
        for node in 1..=3 {
            assert!(Network::insert_node_into_election_slot(attestation, node));
        }
        let slots = SubnetNodeElectionSlots::<Test>::get(attestation);
        assert_eq!(TotalElectableNodes::<Test>::get(), 3);

        let reputation = SubnetReputation::<Test>::get(subnet);
        let block = System::block_number();
        Network::do_epoch_preliminaries(&mut WeightMeter::new(), block, block / EpochLength::get());
        assert_eq!(SubnetReputation::<Test>::get(subnet), reputation);

        for node in 1..=2 {
            let validator = SubnetNodeValidatorId::<Test>::get(subnet, node).unwrap();
            assert_ok!(Network::remove_subnet_node(
                RuntimeOrigin::signed(ValidatorColdkey::<Test>::get(validator).unwrap()),
                subnet,
                node,
            ));
        }
        assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 2);
        assert_eq!(TotalElectableNodes::<Test>::get(), 3);
        Network::do_epoch_preliminaries(&mut WeightMeter::new(), block, block / EpochLength::get());
        assert_eq!(
            SubnetReputation::<Test>::get(subnet),
            Network::decrease_rep(
                reputation,
                LessThanMinNodesSubnetReputationFactor::<Test>::get(),
                None,
            )
        );
        // The already-open roster is immutable even when physical membership changes.
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch)
                .unwrap()
                .nodes
                .len(),
            4
        );

        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        assert_ok!(Network::owner_deactivate_subnet(
            RuntimeOrigin::signed(owner),
            subnet
        ));
        assert!(!SubnetsData::<Test>::contains_key(subnet));
        assert_eq!(TotalElectableNodes::<Test>::get(), 3);
        assert_eq!(TotalSubnetElectableNodes::<Test>::get(attestation), 3);
        assert_eq!(SubnetNodeElectionSlots::<Test>::get(attestation), slots);
        for node in 1..=3 {
            assert_eq!(
                NodeElectionSlotIndex::<Test>::get(attestation, node),
                Some(node - 1)
            );
        }
    });
}

#[test]
fn active_registration_enables_scoring_and_rewards_from_the_next_epoch() {
    for direct in [false, true] {
        for offset in [0, EpochLength::get() / 2, EpochLength::get() - 1] {
            new_test_ext().execute_with(|| {
                let (subnet, epoch) = fixture();
                let previous = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
                System::set_block_number(previous.start_block + offset);
                let validator = SubnetNodeValidatorId::<Test>::get(subnet, 1).unwrap();
                let coldkey = ValidatorColdkey::<Test>::get(validator).unwrap();
                drop(Balances::deposit_creating(&coldkey, 10_000 * Q));
                let balance_before = Balances::free_balance(&coldkey);
                let stake = SubnetMinStakeBalance::<Test>::get(subnet);
                let burn = Network::calculate_burn_amount(subnet);
                let total_before = TotalNodes::<Test>::get();
                let admitted_before = TotalAdmittedNodes::<Test>::get();
                let registrations_before = NodeRegistrationsThisEpoch::<Test>::get(subnet);
                let electable_before = TotalElectableNodes::<Test>::get();

                // Queue capacity, maturity, churn and paused queue time cannot delay Matrix admission.
                MaxRegisteredNodes::<Test>::insert(subnet, 0);
                SubnetNodeQueueEpochs::<Test>::insert(subnet, u32::MAX);
                ChurnLimit::<Test>::insert(subnet, 0);
                TotalNetworkPausedBlocks::<Test>::put(3 * EpochLength::get());
                let register = if direct {
                    Network::do_register_subnet_node
                } else {
                    Network::register_subnet_node
                };
                assert_ok!(register(
                    RuntimeOrigin::signed(coldkey.clone()),
                    validator,
                    subnet,
                    Some(account(9001)),
                    Some(PeerInfo::<Test> {
                        peer_id: peer(9001),
                        multiaddr: None
                    }),
                    None,
                    None,
                    stake,
                    None,
                    None,
                    burn,
                ));
                let node = TotalSubnetNodeUids::<Test>::get(subnet);
                let admitted = SubnetNodesData::<Test>::get(subnet, node);
                assert_eq!(admitted.validator_id, validator);
                assert_eq!(admitted.classification.node_class, SubnetNodeClass::Active);
                assert_eq!(admitted.classification.start_epoch, epoch + 1);
                assert!(!SubnetNodeQueue::<Test>::contains_key(subnet));
                assert_eq!(
                    QueuedSubnetNodesData::<Test>::iter_prefix(subnet).count(),
                    0
                );
                assert_eq!(TotalSubnetNodes::<Test>::get(subnet), 5);
                assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 5);
                assert_eq!(TotalNodes::<Test>::get(), total_before + 1);
                assert_eq!(TotalAdmittedNodes::<Test>::get(), admitted_before + 1);
                assert_eq!(
                    NodeRegistrationsThisEpoch::<Test>::get(subnet),
                    registrations_before + 1
                );
                assert!(!SubnetNodeElectionSlots::<Test>::contains_key(subnet));
                assert!(!NodeElectionSlotIndex::<Test>::contains_key(subnet, node));
                assert!(!TotalSubnetElectableNodes::<Test>::contains_key(subnet));
                assert_eq!(TotalElectableNodes::<Test>::get(), electable_before);
                assert_eq!(
                    Network::get_subnet_info(subnet)
                        .unwrap()
                        .total_electable_nodes,
                    0
                );
                assert_eq!(
                    Network::get_subnet_node_info(subnet, node)
                        .unwrap()
                        .node_slot_index,
                    None
                );
                assert_eq!(
                    Balances::free_balance(&coldkey),
                    balance_before - stake - burn
                );
                assert_eq!(NodeSubnetStake::<Test>::get(node, subnet), stake);
                assert_eq!(
                    SubnetNodeIdHotkey::<Test>::get(subnet, node),
                    Some(account(9001))
                );
                assert_eq!(PeerIdSubnetNodeId::<Test>::get(subnet, peer(9001)), node);
                assert!(ValidatorSubnetNodes::<Test>::get(validator)[&subnet].contains(&node));
                assert!(network_events().contains(&Event::SubnetNodeAdmitted {
                    subnet_id: subnet,
                    subnet_node_id: node,
                }));
                assert!(network_events().contains(&Event::SubnetNodeRegistered {
                    subnet_id: subnet,
                    subnet_node_id: node,
                    validator_id: validator,
                    coldkey: coldkey.clone(),
                    hotkey: Some(account(9001)),
                    stake,
                    burn_amount: burn,
                }));

                assert!(!previous.valid_scores(1, &scores(&[(node, 1)])));
                Network::open_matrix_round(subnet, epoch);
                assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(previous));
                assert_noop!(
                    Network::commit_matrix_scores(
                        RuntimeOrigin::signed(account(9001)),
                        subnet,
                        epoch,
                        node,
                        Default::default()
                    ),
                    Error::<Test>::InvalidValidatorId
                );
                ValidatorNodeDelegateStakeWeightUpdateInterval::<Test>::put(0);
                assert_ok!(Network::set_validator_node_delegate_stake_weights(
                    RuntimeOrigin::signed(coldkey),
                    vec![(subnet, 1, Q / 2), (subnet, node, Q / 2)],
                ));
                set_block_to_subnet_slot_epoch(epoch + 1, subnet);
                Network::on_initialize(System::block_number());
                let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
                assert!(next.nodes.contains(&MatrixNode {
                    id: node,
                    validator_id: validator
                }));
                assert!(next.valid_scores(1, &scores(&[(node, 1)])));
                assert_eq!(
                    next.node(node).map(|entry| entry.validator_id),
                    Some(validator)
                );
                assert!(next.stake.weights[&node] > 0);
                FinalSubnetEmissionWeights::<Test>::insert(
                    epoch + 2,
                    FinalSubnetEmissionWeights::<Test>::get(epoch + 1),
                );
                submit(subnet, epoch + 1, &[1, 2, 3, 4, node]);
                set_block_to_subnet_slot_epoch(epoch + 2, subnet);
                Network::on_initialize(System::block_number());
                let result = MatrixResults::<Test>::get(subnet, epoch + 1).unwrap();
                assert_eq!(result.outcome, MatrixOutcome::Accepted);
                assert!(result.nodes[&node].has_received_assessment);
                assert!(result.nodes[&node].has_accuracy_reference);
                assert!(result.nodes[&node].weight > 0);
                assert!(NodeSubnetStake::<Test>::get(node, subnet) > stake);
                assert!(!SubnetNodeProbationProgress::<Test>::contains_key(
                    subnet, node
                ));
                assert!(!network_events().iter().any(|event| matches!(
                    event, Event::SubnetNodePromoted { subnet_id, subnet_node_id, .. }
                    if *subnet_id == subnet && *subnet_node_id == node
                )));
                assert!(!SubnetNodeQueue::<Test>::contains_key(subnet));
            });
        }
    }
}

#[test]
fn newcomer_is_excluded_when_the_current_round_opens_late() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::remove(subnet, epoch);
        let validator = SubnetNodeValidatorId::<Test>::get(subnet, 1).unwrap();
        let coldkey = ValidatorColdkey::<Test>::get(validator).unwrap();
        drop(Balances::deposit_creating(&coldkey, 10_000 * Q));
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey),
            validator,
            subnet,
            None,
            None,
            None,
            None,
            SubnetMinStakeBalance::<Test>::get(subnet),
            None,
            None,
            u128::MAX
        ));
        let node = TotalSubnetNodeUids::<Test>::get(subnet);
        Network::open_matrix_round(subnet, epoch);
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert!(!round.nodes.iter().any(|n| n.id == node));
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::on_initialize(System::block_number());
        assert!(MatrixRounds::<Test>::get(subnet, epoch + 1)
            .unwrap()
            .nodes
            .iter()
            .any(|n| n.id == node));
    });
}

#[test]
fn newcomers_reach_consensus_after_all_bootstrap_nodes_leave() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let original_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let validator = SubnetNodeValidatorId::<Test>::get(subnet, 1).unwrap();
        let coldkey = ValidatorColdkey::<Test>::get(validator).unwrap();
        drop(Balances::deposit_creating(&coldkey, 10_000 * Q));
        let stake = SubnetMinStakeBalance::<Test>::get(subnet);
        let mut newcomers = Vec::new();
        for _ in 0..3 {
            assert_ok!(Network::register_subnet_node(
                RuntimeOrigin::signed(coldkey.clone()),
                validator,
                subnet,
                None,
                None,
                None,
                None,
                stake,
                None,
                None,
                u128::MAX,
            ));
            newcomers.push(TotalSubnetNodeUids::<Test>::get(subnet));
        }
        for node in 1..=4 {
            let owner_id = SubnetNodeValidatorId::<Test>::get(subnet, node).unwrap();
            assert_ok!(Network::remove_subnet_node(
                RuntimeOrigin::signed(ValidatorColdkey::<Test>::get(owner_id).unwrap()),
                subnet,
                node,
            ));
        }
        assert_eq!(TotalSubnetNodes::<Test>::get(subnet), 3);
        assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 3);
        assert_eq!(TotalSubnetElectableNodes::<Test>::get(subnet), 0);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch),
            Some(original_round)
        );
        ValidatorNodeDelegateStakeWeightUpdateInterval::<Test>::put(0);
        assert_ok!(Network::set_validator_node_delegate_stake_weights(
            RuntimeOrigin::signed(coldkey.clone()),
            vec![
                (subnet, newcomers[0], Q / 3),
                (subnet, newcomers[1], Q / 3),
                (subnet, newcomers[2], Q - 2 * (Q / 3)),
            ],
        ));
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::on_initialize(System::block_number());
        let round = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(
            round.nodes.iter().map(|node| node.id).collect::<Vec<_>>(),
            newcomers
        );
        FinalSubnetEmissionWeights::<Test>::insert(
            epoch + 2,
            FinalSubnetEmissionWeights::<Test>::get(epoch + 1),
        );
        submit(subnet, epoch + 1, &newcomers);
        set_block_to_subnet_slot_epoch(epoch + 2, subnet);
        Network::on_initialize(System::block_number());
        let result = MatrixResults::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_nodes, 3);
        for &node in &newcomers {
            assert!(result.nodes[&node].weight > 0);
            assert!(NodeSubnetStake::<Test>::get(node, subnet) > stake);
            assert!(!SubnetNodeProbationProgress::<Test>::contains_key(
                subnet, node
            ));
        }

        // Removing an immediately admitted newcomer cleans membership but preserves stake ownership.
        let node = newcomers[0];
        let stake = NodeSubnetStake::<Test>::get(node, subnet);
        let total_nodes = TotalNodes::<Test>::get();
        let total_admitted = TotalAdmittedNodes::<Test>::get();
        let total_electable = TotalElectableNodes::<Test>::get();
        assert_ok!(Network::remove_subnet_node(
            RuntimeOrigin::signed(coldkey),
            subnet,
            node,
        ));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, node));
        assert!(!SubnetNodeElectionSlots::<Test>::get(subnet).contains(&node));
        assert!(!NodeElectionSlotIndex::<Test>::contains_key(subnet, node));
        assert!(!ValidatorSubnetNodes::<Test>::get(validator)[&subnet].contains(&node));
        assert_eq!(TotalSubnetNodes::<Test>::get(subnet), 2);
        assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 2);
        assert_eq!(TotalSubnetElectableNodes::<Test>::get(subnet), 0);
        assert_eq!(TotalNodes::<Test>::get(), total_nodes - 1);
        assert_eq!(TotalAdmittedNodes::<Test>::get(), total_admitted - 1);
        assert_eq!(TotalElectableNodes::<Test>::get(), total_electable);
        assert_eq!(
            SubnetNodeValidatorId::<Test>::get(subnet, node),
            Some(validator)
        );
        assert_eq!(NodeSubnetStake::<Test>::get(node, subnet), stake);
    });
}

fn raw_row(round: &TestMatrixRound, node: u32, score: u128) -> MatrixScores<Test> {
    round
        .nodes
        .iter()
        .filter(|n| n.id != node)
        .map(|n| SubnetNodeConsensusData {
            subnet_node_id: n.id,
            score,
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

pub(super) fn submit(subnet: u32, epoch: u32, nodes: &[u32]) {
    let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
    let rows = nodes
        .iter()
        .map(|&node| (node, raw_row(&round, node, Q / 2)))
        .collect();
    submit_rows(subnet, epoch, &rows);
}

pub(super) fn submit_rows(subnet: u32, epoch: u32, rows: &BTreeMap<u32, MatrixScores<Test>>) {
    let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
    System::set_block_number(round.start_block);
    for (&node, row) in rows {
        let hash = Network::matrix_commitment(subnet, epoch, node, &round, row, &[node as u8; 32]);
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, node).unwrap();
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            node,
            hash
        ));
    }
    System::set_block_number(round.reveal_block);
    for (&node, row) in rows {
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, node).unwrap();
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            node,
            row.clone(),
            [node as u8; 32]
        ));
    }
}

#[test]
fn normalization_is_exact_scale_invariant_and_full_width() {
    let a = normalized(&[(1, 1), (2, 2), (3, 3)]);
    assert_eq!(a, normalized(&[(1, 100), (2, 200), (3, 300)]));
    assert_eq!(a.iter().map(|s| s.score).sum::<u128>(), Q);
    let maximum = normalized(&[(1, u128::MAX), (2, u128::MAX), (3, u128::MAX)]);
    assert_eq!(maximum.iter().map(|s| s.score).sum::<u128>(), Q);
    assert!(maximum[0].score >= maximum[1].score);
    assert!(normalized(&[(1, 0), (2, 0)]).iter().all(|s| s.score == 0));
}

#[test]
fn normalization_breaks_remainder_ties_by_id_not_vector_position() {
    let values = [
        (0, U256::zero()),
        (u32::MAX, U256::from(u128::MAX)),
        (7, U256::from(u128::MAX)),
        (257, U256::from(u128::MAX)),
    ];
    // The lowest positive node ID receives the one leftover Q18 unit, although
    // it is neither the first vector entry nor the first positive value.
    assert_eq!(math::normalize(&values), vec![0, Q / 3, Q / 3 + 1, Q / 3]);
    assert_eq!(
        math::normalize(&[(99, U256::zero()), (0, U256::zero())]),
        vec![0, 0]
    );
    assert!(math::normalize(&[]).is_empty());
}

/// Inputs are independent of the normalization implementation. The corpus includes
/// sparse IDs (including 0 and u32::MAX), sibling identities, empty/partial rows,
/// zeros, full-width scores/stake, all blend endpoints, and tiny accuracy cutoffs.
fn indexed_scoring_case(
    count: u32,
    case: u32,
) -> (TestMatrixRound, BTreeMap<u32, MatrixScores<Test>>) {
    let mut round = pure_round(count);
    for (index, node) in round.nodes.iter_mut().enumerate() {
        if case % 2 == 0 {
            node.id = if index + 1 == count as usize {
                u32::MAX
            } else {
                index as u32 * 257
            };
        }
        node.validator_id = index as u32 % 3;
    }
    round.roster_hash = BlakeTwo256::hash_of(&round.nodes);
    round.parameters.accuracy_weight = [0, Q, Q / 2, Q / 3, Q - 1][case as usize % 5];
    round.parameters.accuracy_error_threshold = [1, Q / 7, Q / 2, Q][case as usize % 4];
    round.stake.weights = round
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let weight = match case % 5 {
                0 => 0,
                1 => 1,
                2 => {
                    u128::MAX / u128::from(count)
                        + u128::from((index as u128) < u128::MAX % u128::from(count))
                }
                3 => {
                    if index < 2 {
                        u128::MAX / 2
                    } else {
                        0
                    }
                }
                _ => {
                    if index % 3 == 0 {
                        0
                    } else {
                        (index as u128 + 1) * Q / 7
                    }
                }
            };
            (node.id, weight)
        })
        .collect();
    round.stake.total_weight = round.stake.weights.values().sum();
    let mut rows = BTreeMap::new();
    for (scorer, node) in round.nodes.iter().enumerate() {
        if case == 0 || (case % 8 == 4 && scorer % 3 != 0) {
            continue;
        }
        let mut row = Vec::new();
        if case != 1 && !(case % 8 == 5 && scorer % 3 == 0) {
            for (target, other) in round.nodes.iter().enumerate() {
                if scorer == target {
                    continue;
                }
                let include = match case % 8 {
                    1 => (scorer + target) % 3 == 0,
                    2 => {
                        target
                            == if scorer + 1 == count as usize {
                                0
                            } else {
                                count as usize - 1
                            }
                    }
                    3 => {
                        target == (scorer + 1) % count as usize
                            || target == (scorer + 2) % count as usize
                    }
                    _ => true,
                };
                if !include {
                    continue;
                }
                let random = u128::from_le_bytes(sp_io::hashing::blake2_128(
                    &(count, case, scorer as u32, target as u32).encode(),
                ));
                let tau = round.parameters.accuracy_error_threshold;
                let score = match case % 7 {
                    0 => 0,
                    1 => u128::MAX,
                    2 => u128::MAX / 2 + random % tau,
                    3 => random % Q,
                    4 => random,
                    5 => (target as u128 + 1) * Q / u128::from(count),
                    _ => [0, tau - 1, tau, Q, u128::MAX][(scorer + target) % 5],
                };
                row.push(SubnetNodeConsensusData {
                    subnet_node_id: other.id,
                    score,
                });
            }
        }
        assert!(round.valid_scores(node.id, &row));
        rows.insert(node.id, row.try_into().unwrap());
    }
    (round, rows)
}

#[test]
fn indexed_scoring_matches_captured_tree_results() {
    // Complete MatrixResult fingerprints from the original tree-based scorer for
    // 64 independent input cases per population. No reference scorer is shipped.
    // See benchmark-results/matrix-indexed-scoring-2026-12-06/baseline-golden.log.
    for (count, expected) in [
        (
            3,
            "442b55a7cb2baa1eda3c9a0f2f51bf174a6e6ad24541d97afe3caa3e030adc8e",
        ),
        (
            4,
            "071b4d83efe19ab8708c57e65c36d836bd15b8164c0230fdee40596c60fb3374",
        ),
        (
            7,
            "ed2272a6f32338e60c957d47fe034db2d5f46ef30ca758a00e609fed1d5ed877",
        ),
        (
            16,
            "9ffd68e619f3309c3ac7986a02a15734b5556068c99141557cb2809efaef217e",
        ),
        (
            63,
            "af75f2fbb665e55abdeb7a9246d4550569681954b718c351419baa83993bb509",
        ),
        (
            64,
            "ee0f403678712842be5f70272bcd7e029e5a3809d0f2afbec0b366d78595d36a",
        ),
        (
            127,
            "bc42f40bfa4ff49d0e5d3d3b1ac23b5b66bdc50b5b1ccaee7870c946d08defed",
        ),
        (
            128,
            "a8d1c36f294f9b144557ea04eec6173ee6faeceaaf91617729e4591801ba2ba7",
        ),
    ] {
        let fingerprints: Vec<_> = (0..64)
            .map(|case| {
                let (round, rows) = indexed_scoring_case(count, case);
                BlakeTwo256::hash_of(&math::calculate(&round, &rows))
            })
            .collect();
        let actual = format!("{:x}", BlakeTwo256::hash_of(&fingerprints));
        assert_eq!(actual, expected, "scoring corpus at {count} nodes");
    }
}

#[test]
fn full_width_scores_reveal_and_settle_at_the_live_node_limit() {
    for (count, value) in [
        (4, Q + 1),
        (4, u128::MAX),
        (NetworkMaxMatrixSubnetNodesUpperBound::get(), u128::MAX),
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture_with_nodes(count);
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                round.as_mut().unwrap().stake = maximum_voting_round(count).stake;
            });
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            let rows: BTreeMap<_, _> = (1..=count)
                .map(|id| (id, raw_row(&round, id, value)))
                .collect();
            let before: Vec<_> = (1..=count)
                .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
                .collect();
            submit_rows(subnet, epoch, &rows);
            for (&id, row) in &rows {
                assert_eq!(
                    MatrixRows::<Test>::get((subnet, epoch, id)),
                    Some(row.clone())
                );
            }
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            assert_eq!(result.revealed_weight, u128::MAX);
            assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
            for (&id, metrics) in &result.nodes {
                assert_eq!(metrics.performance, value);
                assert_eq!(metrics.accuracy, Q);
                assert!(NodeSubnetStake::<Test>::get(id, subnet) > before[id as usize - 1]);
            }
            let paid: Vec<_> = (1..=count)
                .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
                .collect();
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(MatrixResults::<Test>::get(subnet, epoch), Some(result));
            assert_eq!(
                (1..=count)
                    .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
                    .collect::<Vec<_>>(),
                paid
            );
        });
    }
}

fn maximum_voting_round(count: u32) -> TestMatrixRound {
    let mut round = pure_round(count);
    let n = u128::from(count);
    round.stake.weights = (1..=count)
        .map(|id| {
            (
                id,
                u128::MAX / n + u128::from(u128::from(id) <= u128::MAX % n),
            )
        })
        .collect();
    round.stake.total_weight = u128::MAX;
    round
}

#[test]
fn full_width_scores_do_not_overflow_at_any_supported_population() {
    for count in 3..=NetworkMaxMatrixSubnetNodesUpperBound::get() {
        let round = maximum_voting_round(count);
        let rows = (1..=count)
            .map(|id| (id, raw_row(&round, id, u128::MAX)))
            .collect();
        let result = math::calculate(&round, &rows);
        assert_eq!(result.revealed_weight, u128::MAX);
        for (&id, metrics) in &result.nodes {
            assert!(metrics.has_received_assessment && metrics.has_accuracy_reference);
            assert_eq!(metrics.performance, u128::MAX);
            assert_eq!(metrics.accuracy, Q);
            let n = u128::from(count);
            assert_eq!(metrics.weight, Q / n + u128::from(u128::from(id) <= Q % n));
        }
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
    }
}

#[test]
fn full_width_scores_do_not_overflow_in_larger_simulated_rosters() {
    // Arithmetic simulation only: populations can exceed the runtime admission/encoding cap.
    type ResearchScores = BoundedVec<SubnetNodeConsensusData, frame_support::traits::ConstU32<512>>;
    for count in [65, 128, 256, 512] {
        let round = maximum_voting_round(count);
        let rows: BTreeMap<u32, ResearchScores> = (1..=count)
            .map(|id| {
                let row: Vec<_> = (1..=count)
                    .filter(|target| *target != id)
                    .map(|target| SubnetNodeConsensusData {
                        subnet_node_id: target,
                        score: u128::MAX,
                    })
                    .collect();
                (id, row.try_into().unwrap())
            })
            .collect();
        let result = math::calculate(&round, &rows);
        assert_eq!(result.revealed_nodes, count);
        assert_eq!(result.revealed_weight, u128::MAX);
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        assert!(result
            .nodes
            .values()
            .all(|n| n.performance == u128::MAX && n.accuracy == Q));
    }
}

#[test]
fn full_width_accuracy_preserves_small_errors_and_clips_large_errors_before_squaring() {
    let mut round = pure_round(3);
    round.stake.weights = BTreeMap::from([(1, u128::MAX / 2), (2, u128::MAX / 2), (3, 1)]);
    round.stake.total_weight = u128::MAX;
    for (tau, error, accuracy) in [
        (Q / 2, 0, Q),
        (Q / 2, 1, Q - 1),
        (Q / 2, Q / 4, 3 * Q / 4),
        (Q / 2, Q / 2, 0),
        (Q / 2, u128::MAX, 0),
        (Q, 0, Q),
        (Q, Q / 2, 3 * Q / 4),
        (Q, Q - 1, 1),
        (1, 0, Q),
        (1, 1, 0),
    ] {
        round.parameters.accuracy_error_threshold = tau;
        let rows = BTreeMap::from([
            (1, scores(&[(3, u128::MAX)])),
            (2, scores(&[(3, u128::MAX - error)])),
        ]);
        let result = math::calculate(&round, &rows);
        for id in [1, 2] {
            assert!(result.nodes[&id].has_accuracy_reference);
            assert_eq!(result.nodes[&id].accuracy, accuracy);
        }
        // Equal assessing stake gives floor((MAX + MAX-error) / 2), without a u128 sum.
        assert_eq!(
            result.nodes[&3].performance,
            u128::MAX - error / 2 - error % 2
        );
        assert_eq!(result.nodes[&3].weight, Q);
    }
}

#[test]
fn full_width_scores_with_excess_total_voting_weight_cancel_before_arithmetic() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let rows = (1..=4)
            .map(|id| (id, raw_row(&round, id, u128::MAX)))
            .collect();
        submit_rows(subnet, epoch, &rows);
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let round = round.as_mut().unwrap();
            round.stake.weights = BTreeMap::from([(1, u128::MAX), (2, u128::MAX), (3, 0), (4, 0)]);
            round.stake.total_weight = u128::MAX;
        });
        // Without aggregate validation, two maximum weighted contributions overflow U256.
        let contribution = U256::from(u128::MAX)
            .checked_mul(U256::from(u128::MAX))
            .unwrap();
        assert!(contribution.checked_add(contribution).is_none());
        let before: Vec<_> = (1..=4)
            .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
            .collect();
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Cancelled
        );
        assert_eq!(
            (1..=4)
                .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
                .collect::<Vec<_>>(),
            before
        );
        assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
    });
}

#[test]
fn full_width_arithmetic_bounds_cover_every_representable_node_count() {
    let max_score = U256::from(u128::MAX);
    let q = U256::from(Q);
    // Even all possible u32 IDs, a more generous bound than any u32 admission limit.
    let nodes = U256::from(u32::MAX) + U256::one();
    assert!(max_score.checked_mul(max_score).is_some()); // Weighted column.
    assert!(nodes.checked_mul(max_score).is_some()); // Sum of received performances.
    assert!(max_score.checked_mul(q).is_some()); // Normalize full-width performances.
    assert!(q.checked_mul(q).unwrap().checked_mul(q).is_some()); // Accuracy/blend numerator.
    assert!(nodes.checked_mul(q).unwrap() <= max_score); // u128 quality accumulator.

    // Hypothetical first overflow in quality_sum if the ID/roster bounds were removed:
    // one perfect Q18 quality per comparable target; at most N-1 targets per scorer.
    let last_safe_targets = u128::MAX / Q;
    assert!(last_safe_targets.checked_mul(Q).is_some());
    assert!((last_safe_targets + 1).checked_mul(Q).is_none());
    let first_overflow_nodes = last_safe_targets + 2;
    assert_eq!(first_overflow_nodes, 340_282_366_920_938_463_465u128);
    assert!(U256::from(first_overflow_nodes) > nodes);
    // The U256 performance total remains safe there, so it is not the first accumulator.
    assert!(U256::from(first_overflow_nodes)
        .checked_mul(max_score)
        .is_some());
}

#[test]
fn matching_independent_vectors_have_perfect_accuracy() {
    let round = pure_round(3);
    let result = math::calculate(&round, &uniform(&round));
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert!(result
        .nodes
        .values()
        .all(|n| n.accuracy == Q && n.performance == Q / 2));
    assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
}

#[test]
fn quadratic_accuracy_matches_examples_and_clips_at_the_default_threshold() {
    let round = pure_round(3);
    assert_eq!(round.parameters.accuracy_error_threshold, Q / 2);
    for (error, expected) in [
        (0, Q),
        (1, Q - 1), // Round the quality down, without first rounding the ratio.
        (Q / 10, 96 * Q / 100),
        (185 * Q / 1000, 8631 * Q / 10000),
        (Q / 4, 3 * Q / 4),
        (Q / 2 - 1, 3),
        (Q / 2, 0),
        (Q / 2 + 1, 0),
        (Q, 0),
    ] {
        let rows = BTreeMap::from([(1, scores(&[(3, error)])), (2, scores(&[(3, 0)]))]);
        let result = math::calculate(&round, &rows);
        // Each node uses the other's score, excluding its own vote. Both error signs agree.
        for id in [1, 2] {
            assert!(result.nodes[&id].has_accuracy_reference);
            assert_eq!(result.nodes[&id].accuracy, expected, "error={error}");
        }
    }
}

#[test]
fn quadratic_accuracy_supports_small_and_full_scale_thresholds() {
    let mut round = pure_round(3);
    for (threshold, error, expected) in [
        (1, 0, Q),
        (1, 1, 0),
        (3, 1, 8 * Q / 9),
        (3, 2, 5 * Q / 9),
        (Q / 20, Q / 40, 3 * Q / 4),
        (Q, Q / 2, 3 * Q / 4),
        (Q, Q - 1, 1),
        (Q, Q, 0),
    ] {
        round.parameters.accuracy_error_threshold = threshold;
        assert!(round.parameters.is_valid());
        let rows = BTreeMap::from([(1, scores(&[(3, error)])), (2, scores(&[(3, 0)]))]);
        assert_eq!(math::calculate(&round, &rows).nodes[&1].accuracy, expected);
    }
    for threshold in [1, 3, Q / 20, Q / 2, Q] {
        round.parameters.accuracy_error_threshold = threshold;
        let mut previous = Q;
        for error in (0..=100).map(|i| i * Q / 100) {
            let rows = BTreeMap::from([(1, scores(&[(3, error)])), (2, scores(&[(3, 0)]))]);
            let accuracy = math::calculate(&round, &rows).nodes[&1].accuracy;
            assert!(accuracy <= previous);
            if error >= threshold {
                assert_eq!(accuracy, 0);
            }
            previous = accuracy;
        }
    }
}

#[test]
fn quadratic_accuracies_are_normalized_into_weights() {
    let mut round = pure_round(3);
    round.parameters.accuracy_weight = Q;
    round.stake.weights = BTreeMap::from([(1, 50), (2, 30), (3, 20)]);
    round.stake.total_weight = 100;
    let rows = BTreeMap::from([
        (1, scores(&[(2, 8 * Q / 10), (3, 2 * Q / 10)])),
        (2, scores(&[(1, 6 * Q / 10), (3, 4 * Q / 10)])),
        (3, scores(&[(1, 2 * Q / 10), (2, 8 * Q / 10)])),
    ]);
    let result = math::calculate(&round, &rows);
    // Mean per-target qualities are .92, .60, .68; their sum is 2.20.
    for (id, accuracy, weight) in [
        (1, 92 * Q / 100, 418_181_818_181_818_182),
        (2, 60 * Q / 100, 272_727_272_727_272_727),
        (3, 68 * Q / 100, 309_090_909_090_909_091),
    ] {
        assert_eq!(result.nodes[&id].accuracy, accuracy);
        assert_eq!(result.nodes[&id].weight, weight);
    }
    assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);

    round.parameters.accuracy_error_threshold = Q / 5;
    let result = math::calculate(&round, &rows);
    assert_eq!(result.nodes[&1].weight, Q / 2);
    assert_eq!(result.nodes[&2].weight, 0);
    assert_eq!(result.nodes[&3].weight, Q / 2);

    let disagreeing = BTreeMap::from([
        (1, scores(&[(2, 0), (3, Q)])),
        (2, scores(&[(1, Q), (3, 0)])),
        (3, scores(&[(1, 0), (2, Q)])),
    ]);
    let result = math::calculate(&round, &disagreeing);
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert!(result
        .nodes
        .values()
        .all(|node| node.has_accuracy_reference && node.accuracy == 0 && node.weight == 0));
}

#[test]
fn quadratic_accuracy_uses_other_nodes_stake_weighted_reference() {
    let mut round = pure_round(4);
    round.stake.weights = BTreeMap::from([(1, 1000), (2, 3), (3, 1), (4, 0)]);
    round.stake.total_weight = 1004;
    let rows = BTreeMap::from([
        (1, scores(&[(4, Q / 10)])),
        (2, scores(&[(4, 2 * Q / 10)])),
        (3, scores(&[(4, 8 * Q / 10)])),
    ]);
    // Node 1's reference is (3 * .2 + 1 * .8) / 4 = .35, excluding its own
    // large stake. Its error is .25 and quadratic quality is .75 at tau=.5.
    assert_eq!(math::calculate(&round, &rows).nodes[&1].accuracy, 3 * Q / 4);
}

#[test]
fn received_performance_uses_scorers_stake_and_excludes_self() {
    let mut round = pure_round(3);
    round.stake.weights = BTreeMap::from([(1, 100), (2, 1), (3, 3)]);
    round.stake.total_weight = 104;
    let rows = BTreeMap::from([
        (1, normalized(&[(2, 1), (3, 1)])),
        (2, normalized(&[(1, 1), (3, 0)])),
        (3, normalized(&[(1, 0), (2, 1)])),
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.nodes[&1].performance, Q / 4);
}

#[test]
fn partial_scores_use_only_each_targets_assessors_and_preserve_absolute_values() {
    let mut round = pure_round(10);
    round.stake.weights.insert(1, 1000);
    round.stake.weights.insert(2, 500);
    round.stake.total_weight = 1508;
    let rows = BTreeMap::from([
        (1, scores(&[(3, Q / 20), (4, 7 * Q / 10)])),
        (2, scores(&[(3, Q / 5)])),
        (5, scores(&[(6, Q)])), // An unrelated sector cannot dilute targets 3 or 4.
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.nodes[&3].performance, Q / 10);
    assert_eq!(result.nodes[&4].performance, 7 * Q / 10);
    assert_eq!(result.nodes[&6].performance, Q);
    assert_eq!(result.nodes[&1].accuracy, 91 * Q / 100);
    assert_eq!(result.nodes[&2].accuracy, 91 * Q / 100);
    assert!(!result.nodes[&5].has_accuracy_reference);
    for id in [1, 2, 5, 7, 8, 9, 10] {
        assert!(!result.nodes[&id].has_received_assessment);
        assert_eq!(result.nodes[&id].weight, 0);
    }
    assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);

    let mut with_zero = rows;
    with_zero.insert(2, scores(&[(3, Q / 5), (4, 0)]));
    let result = math::calculate(&round, &with_zero);
    assert_eq!(result.nodes[&4].performance, 7 * Q / 15);
    // Errors .15 and .7 give qualities .91 and 0 at tau=.5. Clip each target
    // before averaging; neither curving the mean error nor the mean square is equivalent.
    assert_eq!(result.nodes[&1].accuracy, 455 * Q / 1000);
}

#[test]
fn receiving_nine_assessments_and_scoring_one_target_has_no_coverage_penalty() {
    let round = pure_round(10);
    let mut rows: BTreeMap<_, _> = (2..=10)
        .map(|id| (id, scores(&[(1, 7 * Q / 10)])))
        .collect();
    rows.insert(1, scores(&[(2, Q / 5)]));
    rows.insert(3, scores(&[(1, 7 * Q / 10), (2, Q / 5)]));
    let result = math::calculate(&round, &rows);
    let node = &result.nodes[&1];
    assert_eq!(node.performance, 7 * Q / 10);
    assert_eq!(node.accuracy, Q);
    assert!(node.has_received_assessment && node.has_accuracy_reference && node.weight > 0);
    assert_eq!(result.nodes[&2].performance, Q / 5);
    assert_eq!(result.nodes[&3].weight, 0); // Accurate scoring cannot replace being assessed.
}

#[test]
fn disjoint_sectors_and_single_assessor_targets_need_no_accuracy_reference() {
    let round = pure_round(6);
    let rows = BTreeMap::from([
        (1, scores(&[(2, Q / 4)])),
        (2, scores(&[(1, Q / 2)])),
        (3, scores(&[(4, Q)])),
        (4, scores(&[(3, Q / 2)])),
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    for id in 1..=4 {
        assert!(result.nodes[&id].has_received_assessment);
        assert!(!result.nodes[&id].has_accuracy_reference);
        assert!(result.nodes[&id].weight > 0);
    }
    for id in [5, 6] {
        assert!(!result.nodes[&id].has_received_assessment);
        assert_eq!(result.nodes[&id].weight, 0);
    }
    assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
}

#[test]
fn zero_only_rows_are_assessments_and_zero_references_are_usable() {
    let round = pure_round(3);
    let rows = BTreeMap::from([
        (1, scores(&[(2, 0), (3, 0)])),
        (2, scores(&[(1, 0), (3, 0)])),
        (3, scores(&[(1, 0), (2, 0)])),
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert_eq!(result.revealed_nodes, 3);
    assert!(result.nodes.values().all(|n| n.performance == 0
        && n.has_received_assessment
        && n.has_accuracy_reference
        && n.accuracy == Q
        && n.weight > 0));
    let mut disagrees = rows;
    disagrees.insert(1, scores(&[(2, Q), (3, Q)]));
    assert_eq!(math::calculate(&round, &disagrees).nodes[&1].accuracy, 0);
}

#[test]
fn sparse_weighted_arithmetic_handles_maximum_stake_and_zero_weight_assessors() {
    let mut round = pure_round(4);
    round.stake.weights = BTreeMap::from([(1, u128::MAX - 1), (2, 1), (3, 0), (4, 0)]);
    round.stake.total_weight = u128::MAX;
    let rows = BTreeMap::from([
        (1, scores(&[(3, u128::MAX)])),
        (2, scores(&[(3, u128::MAX)])),
        (3, scores(&[(1, u128::MAX), (4, u128::MAX)])),
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.nodes[&3].performance, u128::MAX);
    assert_eq!(result.nodes[&3].weight, Q);
    assert_eq!(result.nodes[&1].accuracy, Q);
    assert_eq!(result.nodes[&2].accuracy, Q);
    assert!(!result.nodes[&1].has_received_assessment);
    assert!(!result.nodes[&4].has_received_assessment);
}

#[test]
fn partial_reveals_settle_and_omitted_nodes_keep_reputation_and_receive_no_rewards() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        SubnetNodeReputation::<Test>::insert(subnet, 4, 80 * Q / 100);
        let before: Vec<_> = (1..=4)
            .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
            .collect();
        let rows = BTreeMap::from([
            (1, scores(&[(2, Q / 5)])),
            (2, scores(&[(1, 7 * Q / 10)])),
            (3, scores(&[(1, 7 * Q / 10), (2, Q / 5)])),
        ]);
        submit_rows(subnet, epoch, &rows);
        for (&id, row) in &rows {
            assert_eq!(
                MatrixRows::<Test>::get((subnet, epoch, id)),
                Some(row.clone())
            );
        }
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.nodes[&1].performance, 7 * Q / 10);
        assert_eq!(result.nodes[&2].performance, Q / 5);
        for id in [1, 2] {
            assert_eq!(result.nodes[&id].accuracy, Q);
            assert!(NodeSubnetStake::<Test>::get(id, subnet) > before[id as usize - 1]);
        }
        for id in [3, 4] {
            assert!(!result.nodes[&id].has_received_assessment);
            assert_eq!(result.nodes[&id].weight, 0);
            assert_eq!(
                NodeSubnetStake::<Test>::get(id, subnet),
                before[id as usize - 1]
            );
        }
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 4),
            Some(80 * Q / 100)
        );
    });
}

#[test]
fn sparse_validation_rejects_invalid_entries_at_reveal_and_settlement() {
    for invalid in [
        scores(&[(1, Q)]),         // Self.
        scores(&[(99, Q)]),        // Outside the roster.
        scores(&[(2, Q), (2, 0)]), // Duplicate.
        scores(&[(3, Q), (2, Q)]), // Out of order.
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            let commitment =
                Network::matrix_commitment(subnet, epoch, 1, &round, &invalid, &[1; 32]);
            let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
            assert_ok!(Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                commitment
            ));
            System::set_block_number(round.reveal_block);
            assert_noop!(
                Network::reveal_matrix_scores(
                    RuntimeOrigin::signed(hotkey),
                    subnet,
                    epoch,
                    1,
                    invalid.clone(),
                    [1; 32]
                ),
                Error::<Test>::InvalidMatrixScores
            );
            assert!(!MatrixRows::<Test>::contains_key((subnet, epoch, 1)));
            MatrixRows::<Test>::insert((subnet, epoch, 1), invalid.clone());
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::Cancelled
            );
        });
    }
}

#[test]
fn sparse_commitment_binds_omissions_and_zero_reveal_is_not_abstention() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = scores(&[(2, 0)]);
        let commitment = Network::matrix_commitment(subnet, epoch, 1, &round, &row, &[1; 32]);
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            commitment
        ));
        System::set_block_number(round.reveal_block);
        for changed in [scores(&[]), scores(&[(2, 0), (3, 0)])] {
            assert_noop!(
                Network::reveal_matrix_scores(
                    RuntimeOrigin::signed(hotkey.clone()),
                    subnet,
                    epoch,
                    1,
                    changed,
                    [1; 32]
                ),
                Error::<Test>::RevealMismatch
            );
        }
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            1,
            row,
            [1; 32]
        ));
        System::assert_last_event(
            Event::<Test>::MatrixScoresRevealed {
                subnet_id: subnet,
                subnet_epoch: epoch,
                subnet_node_id: 1,
                abstained: false,
            }
            .into(),
        );
        SubnetNodeReputation::<Test>::insert(subnet, 2, 80 * Q / 100);
        SubnetNodeReputation::<Test>::insert(subnet, 3, 80 * Q / 100);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert!(result.nodes[&2].has_received_assessment);
        assert!(!result.nodes[&3].has_received_assessment);
        assert!(SubnetNodeReputation::<Test>::get(subnet, 2).unwrap() < 80 * Q / 100);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 3),
            Some(80 * Q / 100)
        );
    });
}

#[test]
fn assessed_workers_share_performance_rewards_without_submitting_scores() {
    let mut round = pure_round(3);
    let rows = BTreeMap::from([(1, normalized(&[(2, 1), (3, 3)]))]);
    for accuracy_weight in [0, Q / 2, Q] {
        round.parameters.accuracy_weight = accuracy_weight;
        let result = math::calculate(&round, &rows);
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert!(!result.nodes[&1].has_received_assessment);
        assert_eq!(result.nodes[&1].weight, 0);
        for (id, performance) in [(2, Q / 4), (3, 3 * Q / 4)] {
            let node = &result.nodes[&id];
            assert!(node.has_received_assessment);
            assert_eq!(node.performance, performance);
            assert_eq!(node.accuracy, 0);
            assert!(!node.has_accuracy_reference);
            // A deliberately disabled performance component cannot pay performance rewards.
            assert_eq!(
                node.weight,
                if accuracy_weight == Q { 0 } else { performance }
            );
        }
    }
}

#[test]
fn explicit_zero_assessment_allows_accuracy_rewards_but_missing_assessment_does_not() {
    let round = pure_round(3);
    let rows = BTreeMap::from([
        (1, scores(&[(2, 3 * Q / 4), (3, 3 * Q / 4)])),
        (2, normalized(&[(1, 0), (3, 1)])),
        (3, normalized(&[(1, 0), (2, 1)])),
    ]);
    let assessed = math::calculate(&round, &rows);
    let node = &assessed.nodes[&1];
    assert!(node.has_received_assessment);
    assert_eq!(node.performance, 0);
    assert_eq!(node.accuracy, 3 * Q / 4);
    assert!(node.weight > 0);
    let alone = math::calculate(&round, &BTreeMap::from([(1, rows[&1].clone())]));
    assert_eq!(alone.nodes[&1].performance, 0);
    assert!(!alone.nodes[&1].has_received_assessment);
    assert_eq!(alone.nodes[&1].weight, 0);
}

#[test]
fn changing_sibling_scores_changes_the_node_based_accuracy_reference() {
    let mut round = pure_round(4);
    round.nodes[1].validator_id = 1;
    let mut rows = uniform(&round);
    let before = math::calculate(&round, &rows).nodes[&1].accuracy;
    rows.insert(2, normalized(&[(1, 1000), (3, 0), (4, 0)]));
    assert_ne!(before, math::calculate(&round, &rows).nodes[&1].accuracy);
}

#[test]
fn blend_endpoints_and_surviving_factor_are_normalized() {
    let mut round = pure_round(3);
    let rows = BTreeMap::from([
        (1, normalized(&[(2, 1), (3, 0)])),
        (2, normalized(&[(1, 1), (3, 0)])),
        (3, normalized(&[(1, 1), (2, 0)])),
    ]);
    round.parameters.accuracy_weight = 0;
    let performance_only = math::calculate(&round, &rows);
    assert_eq!(performance_only.nodes[&3].weight, 0);
    assert_eq!(
        performance_only
            .nodes
            .values()
            .map(|n| n.weight)
            .sum::<u128>(),
        Q
    );
    round.parameters.accuracy_weight = Q;
    let accuracy_only = math::calculate(&round, &rows);
    assert_eq!(
        accuracy_only.nodes.values().map(|n| n.weight).sum::<u128>(),
        Q
    );
    // All performance is assigned to a worker that does not submit scores.
    let worker = pure_round(4);
    let rows = (1..=3)
        .map(|id| {
            (
                id,
                normalized(
                    &worker
                        .nodes
                        .iter()
                        .filter(|n| n.id != id)
                        .map(|n| (n.id, u128::from(n.id == 4)))
                        .collect::<Vec<_>>(),
                ),
            )
        })
        .collect();
    let result = math::calculate(&worker, &rows);
    assert_eq!(result.nodes[&4].weight, Q / 2);
    assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
}

#[test]
fn any_nonzero_reveal_is_accepted_regardless_of_turnout_stake_share_or_identity_count() {
    let mut round = pure_round(64);
    // Two revealers have a negligible share of total frozen voting stake.
    round.stake.weights.values_mut().for_each(|w| *w = Q);
    round.stake.weights.insert(1, 1);
    round.stake.weights.insert(2, 1);
    round.stake.total_weight = 62 * Q + 2;
    for node in &mut round.nodes {
        node.validator_id = 1;
    }
    let all = uniform(&round);
    for count in [1, 2] {
        let rows = all
            .iter()
            .take(count)
            .map(|(id, row)| (*id, row.clone()))
            .collect();
        let result = math::calculate(&round, &rows);
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_nodes, count as u32);
        assert_eq!(result.revealed_weight, count as u128);
        assert!(result
            .nodes
            .range(3..)
            .all(|(_, node)| node.weight > 0 && node.has_received_assessment));
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        if count == 1 {
            assert!(!result.nodes[&1].has_received_assessment);
            assert_eq!(result.nodes[&1].weight, 0);
        }
    }
}

#[test]
fn identical_node_rows_and_weights_produce_identical_results_under_any_ownership() {
    let mut round = pure_round(4);
    let rows = BTreeMap::from([
        (1, normalized(&[(2, 8), (3, 1), (4, 1)])),
        (2, normalized(&[(1, 3), (3, 5), (4, 2)])),
        (3, normalized(&[(1, 2), (2, 4), (4, 4)])),
        (4, normalized(&[(1, 6), (2, 1), (3, 3)])),
    ]);
    let expected = math::calculate(&round, &rows);
    for node in &mut round.nodes {
        node.validator_id = 1;
    }
    assert_eq!(math::calculate(&round, &rows), expected);
}

#[test]
fn empty_and_abstaining_rounds_have_no_scores_but_zero_stake_reveals_are_valid() {
    let mut round = pure_round(4);
    let empty: BTreeMap<u32, MatrixScores<Test>> = BTreeMap::new();
    assert_eq!(
        math::calculate(&round, &empty).outcome,
        MatrixOutcome::NoScores
    );
    let abstentions = round
        .nodes
        .iter()
        .map(|node| (node.id, MatrixScores::<Test>::default()))
        .collect();
    let result = math::calculate(&round, &abstentions);
    assert_eq!(result.outcome, MatrixOutcome::NoScores);
    assert_eq!(result.revealed_nodes, 0);
    round.stake.weights.values_mut().for_each(|w| *w = 0);
    round.stake.total_weight = 0;
    let result = math::calculate(&round, &uniform(&round));
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert_eq!(result.revealed_nodes, 4);
    assert_eq!(result.revealed_weight, 0);
    assert!(result.nodes.values().all(|node| node.weight == 0));
}

#[test]
fn zero_voting_weight_can_earn_without_influencing_other_nodes() {
    let mut round = pure_round(4);
    round.stake.weights.insert(4, 0);
    round.stake.total_weight = 3;
    let rows = uniform(&round);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert!(result.nodes[&4].weight > 0);
    assert_eq!(result.revealed_nodes, 4);
}

#[test]
fn no_external_voting_weight_means_no_node_reward_at_any_blend() {
    let mut round = pure_round(3);
    round.stake.weights = BTreeMap::from([(1, 100), (2, 0), (3, 0)]);
    round.stake.total_weight = 100;
    let rows = uniform(&round);
    for accuracy_weight in [0, Q / 2, Q] {
        round.parameters.accuracy_weight = accuracy_weight;
        let result = math::calculate(&round, &rows);
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.nodes[&1].performance, 0);
        assert!(!result.nodes[&1].has_accuracy_reference);
        assert_eq!(result.nodes[&1].weight, 0);
        // Nodes 2 and 3 are assessed by node 1 and can earn despite their own zero stake.
        assert!(result.nodes[&2].performance > 0 && result.nodes[&3].performance > 0);
        assert_eq!(result.nodes[&2].weight + result.nodes[&3].weight, Q);
    }
}

#[test]
fn matrix_and_attestation_share_voting_arithmetic_with_separate_policy_sources() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(
            round.stake,
            Network::snapshot_consensus_voting_weights(
                subnet,
                &round.voting,
                &round
                    .nodes
                    .iter()
                    .map(|node| (node.id, node.validator_id))
                    .collect()
            )
        );
        let validator = round.node(1).unwrap().validator_id;
        ValidatorDelegateStakeBalance::<Test>::insert(validator, u128::MAX);
        ValidatorNodeDelegateStakeWeights::<Test>::mutate(validator, |weights| {
            weights.insert((subnet, 1), Q / 7);
        });
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), round);
        let mut policy = AttestationPolicySnapshot::default();
        for decay in [0, Q / 2, Q] {
            for power in [Q / 2, Q] {
                policy.consensus_validator_node_count_decay = decay;
                policy.consensus_validator_stake_weight_power = power;
                let parameters = MatrixVotingParameters {
                    validator_node_count_decay: decay,
                    validator_stake_weight_power: power,
                };
                assert_ok!(Network::owner_set_matrix_voting_parameters(
                    RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
                    subnet,
                    parameters
                ));
                Network::open_matrix_round(subnet, epoch + 1);
                let next = MatrixRounds::<Test>::take(subnet, epoch + 1).unwrap();
                assert_eq!(next.voting.validator_node_count_decay, decay);
                assert_eq!(next.voting.validator_stake_weight_power, power);
                assert_eq!(
                    next.stake,
                    Network::snapshot_consensus_voting_weights(
                        subnet,
                        &policy,
                        &next
                            .nodes
                            .iter()
                            .map(|node| (node.id, node.validator_id))
                            .collect()
                    )
                );
            }
        }
    });
}

#[test]
fn a_single_validator_can_register_activate_and_complete_a_three_node_matrix_round() {
    new_test_ext().execute_with(|| {
        increase_epochs(50);
        RequireSubnetRegistrationWhitelist::<Test>::put(false);
        let coldkey = account(777);
        drop(Balances::deposit_creating(&coldkey, 1_000_000 * Q));
        assert_ok!(Network::register_validator(
            RuntimeOrigin::signed(coldkey.clone()),
            account(778),
            0,
            None,
            None,
        ));
        let validator = ColdkeyValidatorId::<Test>::get(&coldkey).unwrap();
        let mut data = default_registration_subnet_data(
            0,
            MaxAttestationSubnetNodes::<Test>::get(),
            b"single-validator-matrix".to_vec(),
            0,
            3,
        );
        data.consensus_mechanism = ConsensusMechanism::Matrix;
        data.initial_validators = BTreeMap::from([(validator, 3)]);
        assert_ok!(Network::register_subnet(
            RuntimeOrigin::signed(coldkey.clone()),
            u128::MAX,
            data
        ));
        let subnet = TotalSubnetUids::<Test>::get();
        assert_ok!(Network::add_subnet_delegate_stake(
            RuntimeOrigin::signed(coldkey.clone()),
            subnet,
            100 * Q,
            1,
        ));
        assert_ok!(Network::add_validator_delegate_stake(
            RuntimeOrigin::signed(coldkey.clone()),
            validator,
            300 * Q,
            1,
        ));
        let registration = SubnetRegistrationEpoch::<Test>::get(subnet).unwrap();
        System::set_block_number(
            (registration + MinSubnetRegistrationEpochs::<Test>::get()) * EpochLength::get(),
        );
        for id in 1..=3 {
            assert_ok!(Network::register_subnet_node(
                RuntimeOrigin::signed(coldkey.clone()),
                validator,
                subnet,
                None,
                Some(PeerInfo::<Test> {
                    peer_id: peer(id),
                    multiaddr: None
                }),
                None,
                None,
                100 * Q,
                None,
                None,
                u128::MAX,
            ));
            if id == 2 {
                // The universal minimum prevents activation with only two nodes.
                assert_noop!(
                    Network::activate_subnet(RuntimeOrigin::signed(coldkey.clone()), subnet),
                    Error::<Test>::SubnetActivationConditionsNotMetYet
                );
            }
        }
        assert_ok!(Network::set_validator_node_delegate_stake_weights(
            RuntimeOrigin::signed(coldkey.clone()),
            vec![
                (subnet, 1, Q / 3 + Q % 3),
                (subnet, 2, Q / 3),
                (subnet, 3, Q / 3)
            ],
        ));
        assert_ok!(Network::activate_subnet(
            RuntimeOrigin::signed(coldkey),
            subnet
        ));
        let epoch = SubnetsData::<Test>::get(subnet)
            .unwrap()
            .consensus_eligible_from_subnet_epoch
            .unwrap();
        set_block_to_subnet_slot_epoch(epoch, subnet);
        Network::on_initialize(System::block_number());
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(round.nodes.len(), 3);
        assert!(round
            .nodes
            .iter()
            .all(|node| node.validator_id == validator));
        assert!(round.stake.weights.values().all(|weight| *weight > 0));
        assert_eq!(
            round.stake,
            Network::snapshot_consensus_voting_weights(
                subnet,
                &round.voting,
                &round
                    .nodes
                    .iter()
                    .map(|node| (node.id, node.validator_id))
                    .collect()
            )
        );
        FinalSubnetEmissionWeights::<Test>::insert(
            epoch + 1,
            DistributionData {
                subnets_emissions: 10 * Q,
                subnet_weights: BTreeMap::from([(subnet, Q)]),
            },
        );
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        submit(subnet, epoch, &[1, 2, 3]);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert!(result
            .nodes
            .values()
            .all(|n| n.has_accuracy_reference && n.accuracy == Q && n.weight > 0));
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(84 * Q / 100)
        );
        assert!(NodeSubnetStake::<Test>::get(1, subnet) > before);
    });
}

#[test]
fn fewer_than_three_targets_cannot_open_or_settle_a_matrix_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        for id in [3, 4] {
            SubnetNodesData::<Test>::remove(subnet, id);
        }
        Network::open_matrix_round(subnet, epoch + 1);
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let round = round.as_mut().unwrap();
            round.nodes.truncate(2);
            round.stake.weights.retain(|id, _| *id <= 2);
            round.stake.total_weight = round.stake.weights.values().sum();
        });
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Cancelled
        );
        assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(Q));
    });
}

#[test]
fn commits_are_bound_and_reveal_failures_are_retryable() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = raw_row(&round, 1, Q);
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        let hash = Network::matrix_commitment(subnet, epoch, 1, &round, &row, &[9; 32]);
        assert_ne!(
            hash,
            Network::matrix_commitment(subnet, epoch + 1, 1, &round, &row, &[9; 32])
        );
        assert_ne!(
            hash,
            Network::matrix_commitment(subnet + 1, epoch, 1, &round, &row, &[9; 32])
        );
        assert_ne!(
            hash,
            Network::matrix_commitment(subnet, epoch, 2, &round, &row, &[9; 32])
        );
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            hash
        ));
        assert_noop!(
            Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                hash
            ),
            Error::<Test>::AlreadyCommitted
        );
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                row.clone(),
                [9; 32]
            ),
            Error::<Test>::NotRevealPeriod
        );
        System::set_block_number(round.reveal_block);
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                row.clone(),
                [8; 32]
            ),
            Error::<Test>::RevealMismatch
        );
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            row.clone(),
            [9; 32]
        ));
        assert_eq!(
            MatrixRows::<Test>::get((subnet, epoch, 1)),
            Some(row.clone())
        );
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                1,
                row,
                [9; 32]
            ),
            Error::<Test>::AlreadyRevealed
        );
    });
}

#[test]
fn frozen_roster_hash_preserves_offchain_commitments_after_membership_changes() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = raw_row(&round, 1, Q);
        let salt = [91; 32];
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();

        // An off-chain client can independently derive the hash from the frozen
        // roster; using the newly stored value produces identical commit bytes.
        let independently_hashed_roster =
            sp_core::H256::from(sp_io::hashing::blake2_256(&round.nodes.encode()));
        assert_eq!(round.roster_hash, independently_hashed_roster);
        let preimage = (
            b"matrix/scores/v1",
            subnet,
            epoch,
            1u32,
            independently_hashed_roster,
            &row,
            &salt,
        )
            .encode();
        let commitment = sp_core::H256::from(sp_io::hashing::blake2_256(&preimage));
        assert_eq!(
            commitment,
            Network::matrix_commitment(subnet, epoch, 1, &round, &row, &salt)
        );
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            commitment
        ));

        // A target leaves after the commit. Reopening the same round must not
        // replace its roster or hash with a snapshot of current membership.
        assert_ok!(Network::perform_remove_subnet_node(subnet, 4));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 4));
        Network::open_matrix_round(subnet, epoch);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch),
            Some(round.clone())
        );
        System::set_block_number(round.reveal_block);
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            1,
            row.clone(),
            salt
        ));
        assert_eq!(MatrixRows::<Test>::get((subnet, epoch, 1)), Some(row));

        // The next epoch receives its own hash, while the original snapshot and
        // commitment remain associated with the original epoch.
        System::set_block_number(round.end_block);
        Network::settle_matrix_round(subnet, epoch + 1);
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(next.nodes.len(), 3);
        assert_eq!(next.roster_hash, BlakeTwo256::hash_of(&next.nodes));
        assert_ne!(next.roster_hash, round.roster_hash);
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(round));
        assert_eq!(
            MatrixCommitments::<Test>::get((subnet, epoch, 1)),
            Some(commitment)
        );
    });
}

#[test]
fn commitment_using_a_different_roster_hash_cannot_reveal() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = raw_row(&round, 1, Q);
        let salt = [92; 32];
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        let different_roster_hash = BlakeTwo256::hash(&round.nodes[..3].encode());
        assert_ne!(different_roster_hash, round.roster_hash);
        let commitment = BlakeTwo256::hash_of(&(
            b"matrix/scores/v1",
            subnet,
            epoch,
            1u32,
            different_roster_hash,
            &row,
            &salt,
        ));
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            commitment
        ));
        System::set_block_number(round.reveal_block);
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                1,
                row,
                salt
            ),
            Error::<Test>::RevealMismatch
        );
        assert!(!MatrixRows::<Test>::contains_key((subnet, epoch, 1)));
    });
}

#[test]
fn invalid_roster_and_wrong_hotkeys_never_write() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert_noop!(
            Network::commit_matrix_scores(
                RuntimeOrigin::signed(account(99999)),
                subnet,
                epoch,
                1,
                Default::default()
            ),
            Error::<Test>::InvalidValidator
        );
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        let row = raw_row(&round, 1, 1);
        let hash = Network::matrix_commitment(subnet, epoch, 1, &round, &row, &[1; 32]);
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            1,
            hash
        ));
        System::set_block_number(round.reveal_block);
        let mut bad = row.clone();
        bad[0].subnet_node_id = 1;
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                bad,
                [1; 32]
            ),
            Error::<Test>::InvalidMatrixScores
        );
        let mut bad = row.clone();
        bad[0].subnet_node_id = bad[1].subnet_node_id;
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                1,
                bad,
                [1; 32]
            ),
            Error::<Test>::InvalidMatrixScores
        );
        System::set_block_number(round.end_block);
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                1,
                row,
                [1; 32]
            ),
            Error::<Test>::NotRevealPeriod
        );
    });
}

#[test]
fn submissions_require_the_authenticated_validator_in_the_frozen_roster() {
    for node in [1, 2, 4] {
        for missing in [false, true] {
            new_test_ext().execute_with(|| {
                let (subnet, epoch) = fixture();
                let hotkey = Network::get_subnet_node_associated_hotkey(subnet, node).unwrap();
                MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                    let round = round.as_mut().unwrap();
                    if missing {
                        round.nodes.retain(|entry| entry.id != node);
                        round.immune_nodes.remove(&node);
                        round.stake.total_weight -= round.stake.weights.remove(&node).unwrap();
                    } else {
                        round
                            .nodes
                            .iter_mut()
                            .find(|entry| entry.id == node)
                            .unwrap()
                            .validator_id += 100;
                    }
                    round.roster_hash = BlakeTwo256::hash_of(&round.nodes);
                });
                assert_noop!(
                    Network::commit_matrix_scores(
                        RuntimeOrigin::signed(hotkey.clone()),
                        subnet,
                        epoch,
                        node,
                        Default::default()
                    ),
                    Error::<Test>::InvalidValidatorId
                );
                let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
                System::set_block_number(round.reveal_block);
                assert_noop!(
                    Network::reveal_matrix_scores(
                        RuntimeOrigin::signed(hotkey),
                        subnet,
                        epoch,
                        node,
                        Default::default(),
                        [0; 32]
                    ),
                    Error::<Test>::InvalidValidatorId
                );
            });
        }
    }
}

#[test]
fn collective_configuration_is_global_immediate_and_open_rounds_stay_frozen() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        let initial = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let updated = MatrixParameters {
            accuracy_weight: Q,
            accuracy_error_threshold: Q / 4,
            ..initial.parameters
        };
        for origin in [
            RuntimeOrigin::signed(owner),
            RuntimeOrigin::signed(account(5555)),
            RuntimeOrigin::none(),
            RuntimeOrigin::root(),
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
        ] {
            assert_noop!(
                Network::set_matrix_config(origin, updated),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        assert_ok!(Network::set_matrix_config(governance_origin(), updated));
        assert_eq!(MatrixConfig::<Test>::get(), updated);
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), initial);
        // A different subnet reads the same global settings, with no per-subnet override.
        let other = subnet + 1;
        let mut data = SubnetsData::<Test>::get(subnet).unwrap();
        data.id = other;
        SubnetsData::<Test>::insert(other, data);
        SubnetSlot::<Test>::insert(other, SubnetSlot::<Test>::get(subnet).unwrap());
        for node in &initial.nodes {
            SubnetNodesData::<Test>::insert(
                other,
                node.id,
                SubnetNodesData::<Test>::get(subnet, node.id),
            );
        }
        SubnetNodeElectionSlots::<Test>::insert(other, (1..=4).collect::<Vec<_>>());
        Network::open_matrix_round(other, epoch);
        assert_eq!(
            MatrixRounds::<Test>::get(other, epoch).unwrap().parameters,
            updated
        );
        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .parameters,
            updated
        );
        assert_eq!(ConsensusMechanism::Matrix.encode(), vec![1]);
    });
}

#[test]
fn quadratic_accuracy_settlement_uses_the_rounds_snapshotted_threshold() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let initial = MatrixConfig::<Test>::get();
        assert_eq!(initial.accuracy_error_threshold, Q / 2);
        let updated = MatrixParameters {
            accuracy_error_threshold: Q / 4,
            ..initial
        };
        assert_ok!(Network::set_matrix_config(governance_origin(), updated));
        System::assert_last_event(
            Event::<Test>::MatrixConfigUpdated {
                parameters: updated,
            }
            .into(),
        );
        let rows = reputation_rows(Q / 4);
        submit_rows(subnet, epoch, &rows);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.nodes[&1].accuracy, 3 * Q / 4);

        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .parameters
                .accuracy_error_threshold,
            Q / 4
        );
        assert_ok!(Network::set_matrix_config(governance_origin(), initial));
        submit_rows(subnet, epoch + 1, &rows);
        Network::settle_matrix_round(subnet, epoch + 2);
        let result = MatrixResults::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert!(result.nodes[&1].has_accuracy_reference);
        assert_eq!(result.nodes[&1].accuracy, 0);
    });
}

#[test]
fn successful_round_uses_existing_reward_splits_and_is_exact_once() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        let before: BTreeMap<_, _> = (1..=4)
            .map(|id| (id, NodeSubnetStake::<Test>::get(id, subnet)))
            .collect();
        let policy = MatrixRounds::<Test>::get(subnet, epoch).unwrap().policy;
        let (rewards, _) = Network::calculate_rewards_with_policy(10 * Q, Q, &policy);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        for id in 1..=4 {
            let gross = Network::percent_mul(result.nodes[&id].weight, rewards.subnet_node_rewards);
            let validator = SubnetNodeValidatorId::<Test>::get(subnet, id).unwrap();
            let operation = Network::prepare_consensus_node_reward(subnet, id, validator, gross);
            let ConsensusOperation::NodeReward {
                amount,
                validator_pool,
                delegate_account,
                ..
            } = operation
            else {
                panic!()
            };
            let (net, _, _) = Network::consensus_node_reward_allocations(
                amount,
                &validator_pool,
                &delegate_account,
            )
            .unwrap();
            assert_eq!(NodeSubnetStake::<Test>::get(id, subnet), before[&id] + net);
        }
        let issuance = Balances::total_issuance();
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(Balances::total_issuance(), issuance);
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::on_initialize(System::block_number());
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        assert!(!SubnetElectedValidator::<Test>::contains_key(
            subnet,
            epoch + 1
        ));
    });
}

#[test]
fn empty_and_abstaining_rounds_retain_allocation_and_leave_reputation_unchanged() {
    for abstain in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let policy = &mut round.as_mut().unwrap().policy;
                policy.min_weight_decrease_reputation_threshold = Q;
            });
            if abstain {
                let rows = (1..=4)
                    .map(|id| (id, MatrixScores::<Test>::default()))
                    .collect();
                submit_rows(subnet, epoch, &rows);
            }
            let before = NodeSubnetStake::<Test>::get(1, subnet);
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::NoScores
            );
            assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
            assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), before);
            // No weighted assessment exists, so absence/minimum-weight penalties do not apply.
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 1),
                Some(80 * Q / 100)
            );
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 1),
                Some(80 * Q / 100)
            );
        });
    }
}

#[test]
fn one_revealer_is_accepted_without_fabricated_accuracy_or_self_assessment() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let policy = &mut round.as_mut().unwrap().policy;
            policy.min_weight_decrease_reputation_threshold = Q / 100;
        });
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        submit(subnet, epoch, &[1]);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_nodes, 1);
        assert!(result.nodes.range(2..).all(|(_, n)| n.performance > 0));
        assert_eq!(result.nodes[&1].weight, 0);
        assert!(!result.nodes[&1].has_received_assessment);
        assert!(result
            .nodes
            .range(2..)
            .all(|(_, n)| n.weight > 0 && n.has_received_assessment));
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        assert_eq!(result.nodes[&1].performance, 0);
        assert!(!result.nodes[&1].has_accuracy_reference);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(80 * Q / 100)
        );
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), before);
        assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 2), Some(Q));
    });
}

#[test]
fn missing_settlement_marker_still_finalizes_an_empty_round_without_penalties() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        ConsensusRoundSettlementStatus::<Test>::remove(subnet, epoch);
        Network::settle_matrix_round(subnet, epoch + 1);
        let after = SubnetNodeReputation::<Test>::get(subnet, 1).unwrap();
        assert_eq!(after, Q);
        assert_eq!(
            ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
            Some(true)
        );
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(after));
    });
}

#[test]
fn two_revealers_and_assessed_workers_receive_rewards_without_quorum() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let round = round.as_mut().unwrap();
            round.policy.min_weight_decrease_reputation_threshold = 0;
            round.stake.weights.insert(1, 1);
            round.stake.weights.insert(2, 1);
            round.stake.total_weight = 200 * Q + 2;
        });
        let before: Vec<_> = (1..=4)
            .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
            .collect();
        submit(subnet, epoch, &[1, 2]);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_weight, 2);
        assert_eq!(result.revealed_nodes, 2);
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        for id in 1..=4 {
            assert!(NodeSubnetStake::<Test>::get(id, subnet) > before[id as usize - 1]);
            if id > 2 {
                assert!(result.nodes[&id].weight > 0);
                assert_eq!(result.nodes[&id].accuracy, 0);
                assert_eq!(SubnetNodeReputation::<Test>::get(subnet, id), Some(Q));
            }
        }
    });
}

#[test]
fn zero_stake_reveals_are_participation_without_fabricated_assessments() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let round = round.as_mut().unwrap();
            round
                .stake
                .weights
                .values_mut()
                .for_each(|weight| *weight = 0);
            round.stake.total_weight = 0;
            round.policy.min_weight_decrease_reputation_threshold = Q;
        });
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        submit(subnet, epoch, &[1, 2, 3, 4]);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_nodes, 4);
        assert_eq!(result.revealed_weight, 0);
        assert!(result
            .nodes
            .values()
            .all(|n| n.performance == 0 && !n.has_accuracy_reference && n.weight == 0));
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(80 * Q / 100)
        );
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), before);
    });
}

#[test]
fn resumed_round_is_cancelled_and_commits_cannot_be_replayed() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        let start = MatrixRounds::<Test>::get(subnet, epoch)
            .unwrap()
            .start_block;
        LastNetworkUnpauseBlock::<Test>::put(start);
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        assert_noop!(
            Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                1,
                Default::default()
            ),
            Error::<Test>::ConsensusRoundCancelled
        );
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Cancelled
        );
        assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
    });
}

#[test]
fn matrix_history_is_pruned_incrementally_without_touching_current_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        Network::settle_matrix_round(subnet, epoch + 1);
        Network::open_matrix_round(subnet, epoch + 129);
        ConsensusHistoryPruneCursor::<Test>::insert(subnet, epoch);
        let mut too_small = WeightMeter::with_limit(Weight::zero());
        Network::prune_consensus_history(&mut too_small, subnet, epoch + 129);
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
        Network::prune_consensus_history(&mut WeightMeter::new(), subnet, epoch + 129);
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch));
        assert!(!MatrixResults::<Test>::contains_key(subnet, epoch));
        assert_eq!(MatrixRows::<Test>::iter_prefix((subnet, epoch)).count(), 0);
        assert_eq!(
            MatrixCommitments::<Test>::iter_prefix((subnet, epoch)).count(),
            0
        );
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch + 129));
    });
}

fn insert_matrix_pruning_history(subnet: u32, epoch: u32, nodes: &[u32]) {
    let round = pure_round(3);
    MatrixResults::<Test>::insert(subnet, epoch, math::calculate(&round, &uniform(&round)));
    MatrixRounds::<Test>::insert(subnet, epoch, round);
    ConsensusRoundSettlementStatus::<Test>::insert(subnet, epoch, true);
    for &node in nodes {
        MatrixRows::<Test>::insert((subnet, epoch, node), scores(&[(2, Q)]));
        MatrixCommitments::<Test>::insert((subnet, epoch, node), BlakeTwo256::hash_of(&node));
    }
}

#[test]
fn matrix_history_cursor_resumes_partial_prefixes_with_both_weight_limits() {
    for persisted in [false, true] {
        let mut ext = new_test_ext();
        let (subnet, epoch) = (41, 7);
        // Identity-hashed u32 keys use SCALE byte order, not numeric node order.
        let nodes = [1, 256, 257, 65_536, 65_537, 2];
        ext.execute_with(|| {
            insert_matrix_pruning_history(subnet, epoch, &nodes);
            for neighbor in [
                (subnet, epoch - 1),
                (subnet, epoch + 1),
                (subnet + 1, epoch),
            ] {
                insert_matrix_pruning_history(neighbor.0, neighbor.1, &nodes);
            }
        });
        if persisted {
            ext.commit_all().unwrap();
        }
        ext.execute_with(|| {
            let row_weight = TestDbWeight::get()
                .reads_writes(2, 1)
                .saturating_add(Weight::from_parts(2_000_000, 8_192));
            let mut ordered = nodes.to_vec();
            ordered.sort_by_key(|node| MatrixRows::<Test>::hashed_key_for((subnet, epoch, *node)));

            for limit in [
                row_weight.saturating_sub(Weight::from_parts(1, 0)),
                row_weight.saturating_sub(Weight::from_parts(0, 1)),
            ] {
                let mut meter = WeightMeter::with_limit(limit);
                assert!(!Network::prune_matrix_round(&mut meter, subnet, epoch));
                assert_eq!(meter.consumed(), Weight::zero());
                assert_eq!(
                    MatrixRows::<Test>::iter_key_prefix((subnet, epoch)).count(),
                    nodes.len()
                );
            }

            // Stop partway through rows, then resume after those overlay deletions.
            let mut meter = WeightMeter::with_limit(row_weight.saturating_mul(2));
            assert!(!Network::prune_matrix_round(&mut meter, subnet, epoch));
            assert_eq!(meter.consumed(), row_weight.saturating_mul(2));
            assert_eq!(
                MatrixRows::<Test>::iter_key_prefix((subnet, epoch)).collect::<Vec<_>>(),
                ordered[2..]
            );
            assert_eq!(
                MatrixCommitments::<Test>::iter_key_prefix((subnet, epoch)).count(),
                nodes.len()
            );

            // Four rows, an empty-row-prefix probe, and two commitments fit this pass.
            let mut meter = WeightMeter::with_limit(row_weight.saturating_mul(7));
            assert!(!Network::prune_matrix_round(&mut meter, subnet, epoch));
            assert_eq!(meter.consumed(), row_weight.saturating_mul(7));
            assert!(MatrixRows::<Test>::iter_key_prefix((subnet, epoch))
                .next()
                .is_none());
            assert_eq!(
                MatrixCommitments::<Test>::iter_key_prefix((subnet, epoch)).collect::<Vec<_>>(),
                ordered[2..]
            );
            assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
            assert!(MatrixResults::<Test>::contains_key(subnet, epoch));
            assert_eq!(
                ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
                Some(true)
            );
        });
        if persisted {
            // Resume on a later block after the partial deletions have reached the backend.
            ext.commit_all().unwrap();
        }
        ext.execute_with(|| {
            let row_weight = TestDbWeight::get()
                .reads_writes(2, 1)
                .saturating_add(Weight::from_parts(2_000_000, 8_192));
            let finish = TestDbWeight::get()
                .writes(3)
                .saturating_add(Weight::from_parts(2_000_000, 32_768));
            // One empty-row probe, four commitments, and an empty-commitment probe.
            let mut meter = WeightMeter::with_limit(row_weight.saturating_mul(6));
            assert!(!Network::prune_matrix_round(&mut meter, subnet, epoch));
            assert_eq!(meter.consumed(), row_weight.saturating_mul(6));
            assert!(MatrixCommitments::<Test>::iter_key_prefix((subnet, epoch))
                .next()
                .is_none());

            let exact_finish = row_weight.saturating_mul(2).saturating_add(finish);
            for limit in [
                exact_finish.saturating_sub(Weight::from_parts(1, 0)),
                exact_finish.saturating_sub(Weight::from_parts(0, 1)),
            ] {
                let mut meter = WeightMeter::with_limit(limit);
                assert!(!Network::prune_matrix_round(&mut meter, subnet, epoch));
                assert_eq!(meter.consumed(), row_weight.saturating_mul(2));
                assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
                assert!(MatrixResults::<Test>::contains_key(subnet, epoch));
                assert_eq!(
                    ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
                    Some(true)
                );
            }
            let mut meter = WeightMeter::with_limit(exact_finish);
            assert!(Network::prune_matrix_round(&mut meter, subnet, epoch));
            assert_eq!(meter.consumed(), exact_finish);
            assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch));
            assert!(!MatrixResults::<Test>::contains_key(subnet, epoch));
            assert!(!ConsensusRoundSettlementStatus::<Test>::contains_key(
                subnet, epoch
            ));
            for (subnet, epoch) in [
                (subnet, epoch - 1),
                (subnet, epoch + 1),
                (subnet + 1, epoch),
            ] {
                assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
                assert!(MatrixResults::<Test>::contains_key(subnet, epoch));
                assert_eq!(
                    ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
                    Some(true)
                );
                for node in nodes {
                    assert_eq!(
                        MatrixRows::<Test>::get((subnet, epoch, node)),
                        Some(scores(&[(2, Q)]))
                    );
                    assert_eq!(
                        MatrixCommitments::<Test>::get((subnet, epoch, node)),
                        Some(BlakeTwo256::hash_of(&node))
                    );
                }
            }
        });
    }
}

#[test]
fn matrix_history_cursor_preserves_the_per_prefix_deletion_bound() {
    let mut ext = new_test_ext();
    let nodes: Vec<_> = (0..NetworkMaxMatrixSubnetNodesUpperBound::get())
        .map(|node| node * 257)
        .collect();
    ext.execute_with(|| insert_matrix_pruning_history(41, 7, &nodes));
    ext.commit_all().unwrap();
    ext.execute_with(|| {
        // A full prefix consumes the deletion bound; exhaustion is confirmed next pass.
        assert!(!Network::prune_matrix_round(&mut WeightMeter::new(), 41, 7));
        assert!(MatrixRows::<Test>::iter_key_prefix((41, 7))
            .next()
            .is_none());
        assert_eq!(
            MatrixCommitments::<Test>::iter_key_prefix((41, 7)).count(),
            nodes.len()
        );
        assert!(MatrixRounds::<Test>::contains_key(41, 7));
        assert!(!Network::prune_matrix_round(&mut WeightMeter::new(), 41, 7));
        assert!(MatrixCommitments::<Test>::iter_key_prefix((41, 7))
            .next()
            .is_none());
        assert!(MatrixRounds::<Test>::contains_key(41, 7));
        assert!(Network::prune_matrix_round(&mut WeightMeter::new(), 41, 7));
        assert!(!MatrixRounds::<Test>::contains_key(41, 7));
        assert!(!MatrixResults::<Test>::contains_key(41, 7));
        assert!(!ConsensusRoundSettlementStatus::<Test>::contains_key(41, 7));
    });
}

#[test]
fn maximum_node_matrix_is_bounded_and_slot_reservation_fits() {
    new_test_ext().execute_with(|| {
        let nodes = NetworkMaxMatrixSubnetNodesUpperBound::get();
        let round = pure_round(nodes);
        let result = math::calculate(&round, &uniform(&round));
        assert_eq!(result.nodes.len(), nodes as usize);
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        assert!(Network::matrix_slot_weight().all_lte(MaximumHooksWeight::get()));
        let (subnet, _) = fixture();
        assert_eq!(Network::subnet_node_capacity(subnet), nodes);
        TotalAdmittedSubnetNodes::<Test>::insert(subnet, nodes);
        assert_noop!(
            Network::perform_admit_subnet_node(
                subnet,
                SubnetState::Active,
                SubnetNode {
                    id: nodes + 1,
                    ..Default::default()
                },
                1
            ),
            Error::<Test>::MaxSubnetNodes
        );
    });
}

#[test]
fn abstention_is_recorded_once_and_has_no_voting_influence_but_allows_performance_rewards() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = MatrixScores::<Test>::default();
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 4).unwrap();
        let hash = Network::matrix_commitment(subnet, epoch, 4, &round, &row, &[4; 32]);
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            4,
            hash
        ));
        submit(subnet, epoch, &[1, 2, 3]);
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            4,
            row,
            [4; 32]
        ));
        let before = NodeSubnetStake::<Test>::get(4, subnet);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_weight, 300 * Q);
        assert_eq!(result.revealed_nodes, 3);
        assert!(result.nodes[&4].weight > 0);
        assert_eq!(result.nodes[&4].accuracy, 0);
        assert!(NodeSubnetStake::<Test>::get(4, subnet) > before);
    });
}

#[test]
fn rotated_hotkey_can_finish_existing_commitment_and_old_key_is_revoked() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = raw_row(&round, 1, 100);
        let old = Network::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
        let hash = Network::matrix_commitment(subnet, epoch, 1, &round, &row, &[1; 32]);
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(old.clone()),
            subnet,
            epoch,
            1,
            hash
        ));
        let new = account(99881);
        // Same authority resolver as the real key-rotation extrinsic.
        SubnetNodeIdHotkey::<Test>::insert(subnet, 1, &new);
        System::set_block_number(round.reveal_block);
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(old),
                subnet,
                epoch,
                1,
                row.clone(),
                [1; 32]
            ),
            Error::<Test>::InvalidValidator
        );
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(new),
            subnet,
            epoch,
            1,
            row,
            [1; 32]
        ));
    });
}

#[test]
fn submissions_check_live_admitted_removals_before_commit_and_reveal() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let node = 2;
        assert_ne!(subnet, node);
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let row = raw_row(&round, node, Q);
        let salt = [93; 32];
        let commitment = Network::matrix_commitment(subnet, epoch, node, &round, &row, &salt);
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, node).unwrap();
        // Other quarantined nodes must not prevent this node from submitting.
        PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |ids| {
            ids.try_insert(4).unwrap();
        });
        let quarantine = |enabled: bool| {
            PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |ids| {
                if enabled {
                    ids.try_insert(node).unwrap();
                } else {
                    ids.remove(&node);
                }
            });
        };
        quarantine(true);
        assert_noop!(
            Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                node,
                commitment
            ),
            Error::<Test>::MatrixNodeQuarantined
        );
        assert!(!MatrixCommitments::<Test>::contains_key((
            subnet, epoch, node
        )));

        quarantine(false);
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet,
            epoch,
            node,
            commitment
        ));
        // Quarantine is live: the successful commit does not authorize a
        // reveal after the admitted-removal set has acquired this node's ID.
        quarantine(true);
        System::set_block_number(round.reveal_block);
        assert_noop!(
            Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey.clone()),
                subnet,
                epoch,
                node,
                row.clone(),
                salt
            ),
            Error::<Test>::MatrixNodeQuarantined
        );
        assert!(!MatrixRows::<Test>::contains_key((subnet, epoch, node)));
        assert_eq!(
            MatrixCommitments::<Test>::get((subnet, epoch, node)),
            Some(commitment)
        );

        quarantine(false);
        assert_ok!(Network::reveal_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch,
            node,
            row.clone(),
            salt
        ));
        assert_eq!(MatrixRows::<Test>::get((subnet, epoch, node)), Some(row));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(round));
    });
}

#[test]
fn opening_uses_admitted_roster_and_eligibility_epoch_without_attestation_election_gates() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture_with_nodes(8);
        let previous = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |ids| {
            ids.try_insert(2).unwrap();
            ids.try_insert(3).unwrap();
        });
        SubnetNodesData::<Test>::mutate(subnet, 6, |node| {
            node.classification.start_epoch = epoch + 2;
        });
        // Attestation election slots do not select Matrix scorers.
        SubnetNodeElectionSlots::<Test>::insert(subnet, vec![8, 6, 5, 3, 2, 1, 1, 999]);
        System::set_block_number(previous.end_block);
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(
            next.nodes.iter().map(|node| node.id).collect::<Vec<_>>(),
            vec![1, 4, 5, 7, 8]
        );
        assert_eq!(
            next.nodes
                .iter()
                .map(|node| (node.id, node.validator_id))
                .collect::<BTreeMap<_, _>>(),
            [1, 4, 5, 7, 8]
                .into_iter()
                .map(|id| (id, previous.node(id).unwrap().validator_id))
                .collect()
        );
        assert_eq!(
            next.stake.weights.keys().copied().collect::<Vec<_>>(),
            vec![1, 4, 5, 7, 8]
        );
        assert_eq!(next.roster_hash, BlakeTwo256::hash_of(&next.nodes));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(previous));
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 4).unwrap();
        assert_ok!(Network::commit_matrix_scores(
            RuntimeOrigin::signed(hotkey),
            subnet,
            epoch + 1,
            4,
            Default::default()
        ));
    });
}

#[test]
fn quarantine_after_reveal_withholds_payment_without_rewriting_scores() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |nodes| {
            nodes.try_insert(1).unwrap();
        });
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.revealed_weight, 400 * Q);
        assert!(result.nodes[&1].weight > 0);
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), before);
    });
}

#[test]
fn failed_node_credits_are_queued_and_retry_exactly_once() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        let stake_total = TotalStake::<Test>::get();
        TotalStake::<Test>::put(u128::MAX);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Accepted
        );
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), before);
        assert_eq!(
            PendingConsensusOperations::<Test>::iter()
                .filter(|(_, op)| matches!(op.operation, ConsensusOperation::NodeReward { .. }))
                .count(),
            4
        );
        TotalStake::<Test>::put(stake_total);
        Network::retry_pending_consensus_operations(
            System::block_number(),
            &mut WeightMeter::new(),
        );
        assert!(NodeSubnetStake::<Test>::get(1, subnet) > before);
        assert_eq!(PendingConsensusOperations::<Test>::iter().count(), 0);
        let after = NodeSubnetStake::<Test>::get(1, subnet);
        Network::settle_matrix_round(subnet, epoch + 1);
        Network::retry_pending_consensus_operations(
            System::block_number(),
            &mut WeightMeter::new(),
        );
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), after);
    });
}

#[test]
fn capacitor_release_uses_shared_split_and_current_release_percentage() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        SubnetRewardCapacitor::<Test>::insert(subnet, 100 * Q);
        SubnetRewardCapacitorReleasePercentage::<Test>::put(Q / 10);
        Network::settle_matrix_round(subnet, epoch + 1);
        // Release 10% of the scheduled 10 TENSOR, not 10% of the stored 100 TENSOR.
        assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 99 * Q);
    });
}

#[test]
fn matrix_workers_ignore_attestation_nonparticipation_reputation_factors() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        // Matrix snapshots do not read Attestation reputation factors.
        SubnetReputationFactorsConfig::<Test>::mutate(subnet, |factors| {
            factors.non_attestor_decrease = Q / 10;
        });
        MatrixRounds::<Test>::remove(subnet, epoch);
        Network::open_matrix_round(subnet, epoch);
        submit(subnet, epoch, &[1, 2, 3]);
        let previous = SubnetNodeReputation::<Test>::get(subnet, 4).unwrap();
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 4), Some(previous));
    });
}

#[test]
fn matrix_and_attestation_rounds_both_qualify_for_emission_allocation() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let name = b"attestation-alongside-matrix".to_vec();
        build_activated_subnet(name.clone(), 0, 4, 10_000 * Q, 100 * Q);
        let attestation = SubnetName::<Test>::get(name).unwrap();
        seed_equal_validator_delegate_stake_for_subnet(attestation);
        let later = Network::get_current_subnet_epoch_as_u32(attestation).max(epoch) + 2;
        Network::open_matrix_round(subnet, later);
        Network::elect_validator(attestation, later);
        let (weights, _) = Network::calculate_subnet_weights(later + 1);
        assert!(weights.get(&subnet).is_some_and(|w| *w > 0));
        assert!(weights.get(&attestation).is_some_and(|w| *w > 0));
        assert!(
            !Network::rpc_get_subnet_epoch_status(subnet)
                .unwrap()
                .within_proposal_attestation_window
        );
    });
}

#[test]
fn removal_cleans_history_without_removing_global_matrix_configuration() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert!(MatrixResults::<Test>::contains_key(subnet, epoch));
        let parameters = MatrixParameters {
            accuracy_weight: 0,
            ..MatrixConfig::<Test>::get()
        };
        assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        assert_ok!(Network::owner_deactivate_subnet(
            RuntimeOrigin::signed(owner),
            subnet
        ));
        assert_eq!(MatrixConfig::<Test>::get(), parameters);
        assert_eq!(
            RemovedSubnetCleanupQueue::<Test>::get(subnet),
            Some(RemovedSubnetCleanupStage::ChurnLimit)
        );
        assert!(MatrixRounds::<Test>::contains_key(subnet, epoch));
        Network::cleanup_removed_subnets(&mut WeightMeter::new());
        assert!(!RemovedSubnetCleanupQueue::<Test>::contains_key(subnet));
        assert!(MatrixCommitments::<Test>::iter_key_prefix((subnet,))
            .next()
            .is_none());
        assert!(MatrixRows::<Test>::iter_key_prefix((subnet,))
            .next()
            .is_none());
        assert!(MatrixResults::<Test>::iter_key_prefix(subnet)
            .next()
            .is_none());
        assert_eq!(MatrixConfig::<Test>::get(), parameters);
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch));
    });
}

#[test]
fn settlement_rejects_missing_extra_and_incomplete_snapshot_weights() {
    for index in [0, 1, 3] {
        for corruption in 0..4 {
            new_test_ext().execute_with(|| {
                let (subnet, epoch) = fixture();
                let before: Vec<_> = (1..=4)
                    .map(|id| {
                        (
                            NodeSubnetStake::<Test>::get(id, subnet),
                            SubnetNodeReputation::<Test>::get(subnet, id),
                        )
                    })
                    .collect();
                MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                    let round = round.as_mut().unwrap();
                    match corruption {
                        0 => {
                            round.nodes.remove(index);
                        }
                        1 => {
                            // Extra zero-weight entries must fail even when the total still matches.
                            round.stake.weights.insert(100 + index as u32, 0);
                        }
                        2 => {
                            round.stake.total_weight -=
                                round.stake.weights.remove(&round.nodes[index].id).unwrap();
                        }
                        _ => {
                            round.immune_nodes.insert(100 + index as u32);
                        }
                    }
                });
                // With no rows, valid evidence would produce NoScores. Cancellation
                // must come from the scorer snapshot rather than row validation.
                Network::settle_matrix_round(subnet, epoch + 1);
                assert_eq!(
                    MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                    MatrixOutcome::Cancelled
                );
                assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
                assert_eq!(
                    ConsensusRoundSettlementStatus::<Test>::get(subnet, epoch),
                    Some(true)
                );
                for id in 1..=4 {
                    assert_eq!(
                        (
                            NodeSubnetStake::<Test>::get(id, subnet),
                            SubnetNodeReputation::<Test>::get(subnet, id),
                        ),
                        before[id as usize - 1]
                    );
                }
                assert!(PendingAdmittedNodeRemovals::<Test>::get(subnet).is_empty());
            });
        }
    }
}

#[test]
fn settlement_rejects_unsorted_and_duplicate_snapshot_rosters() {
    for duplicate in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let nodes = &mut round.as_mut().unwrap().nodes;
                if duplicate {
                    // Every scorer still exists; only uniqueness is invalid.
                    nodes.insert(1, nodes[1].clone());
                } else {
                    nodes.swap(1, 2);
                }
            });
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::Cancelled
            );
            assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
        });
    }
}

#[test]
fn settlement_accepts_gaps_and_partial_reveals_in_the_frozen_roster() {
    // Every roster member can score, but only a subset needs to reveal.
    for scorers in [[1, 3], [1, 4], [3, 4]] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let round = round.as_mut().unwrap();
                round.nodes.retain(|node| node.id != 2);
                round.immune_nodes.remove(&2);
                round.roster_hash = BlakeTwo256::hash_of(&round.nodes);
                round.stake.weights.remove(&2);
                round.stake.total_weight = round.stake.weights.values().sum();
            });
            // The frozen roster has IDs [1, 3, 4]. Live membership still includes node 2.
            let before: Vec<_> = (1..=4)
                .map(|id| NodeSubnetStake::<Test>::get(id, subnet))
                .collect();
            submit(subnet, epoch, &scorers);
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            assert_eq!(result.revealed_nodes, 2);
            assert_eq!(
                result.nodes.keys().copied().collect::<Vec<_>>(),
                vec![1, 3, 4]
            );
            let worker = [1, 3, 4]
                .into_iter()
                .find(|id| !scorers.contains(id))
                .unwrap();
            assert!(!result.nodes[&worker].has_accuracy_reference);
            for id in [1, 3, 4] {
                assert!(NodeSubnetStake::<Test>::get(id, subnet) > before[id as usize - 1]);
            }
            assert_eq!(NodeSubnetStake::<Test>::get(2, subnet), before[1]);
        });
    }
}

#[test]
fn inconsistent_evidence_cancels_instead_of_overflowing_or_paying() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        submit(subnet, epoch, &[1, 2, 3, 4]);
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            round.as_mut().unwrap().stake.total_weight = 0
        });
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Cancelled
        );
        assert_eq!(SubnetRewardCapacitor::<Test>::get(subnet), 10 * Q);
    });
}

#[test]
fn linear_reputation_rates_match_independent_examples() {
    let parameters = MatrixReputation::default();
    assert_eq!(parameters.reputation_gain_min_accuracy, 90 * Q / 100);
    assert_eq!(parameters.reputation_gain_peer_factor, 95 * Q / 100);
    assert_eq!(parameters.reputation_accuracy_tolerance, Q / 10);
    assert_eq!(parameters.max_reputation_increase, Q / 20);
    assert_eq!(parameters.max_reputation_decrease, Q / 10);
    // Perfect peers give a 90% loss cutoff and a 95% gain cutoff.
    for (accuracy, increase, decrease) in [
        (Q, Q / 20, 0),
        (97 * Q / 100, Q / 50, 0),
        (95 * Q / 100, 0, 0),
        (92 * Q / 100, 0, 0),
        (90 * Q / 100, 0, 0),
        (72 * Q / 100, 0, Q / 50),
        (45 * Q / 100, 0, Q / 20),
        (0, 0, Q / 10),
    ] {
        assert_eq!(
            math::reputation_rates(&parameters, accuracy, cutoffs(95 * Q / 100, 90 * Q / 100)),
            (increase, decrease)
        );
    }
}

#[test]
fn reputation_rates_are_bounded_monotone_and_allow_disabling_each_direction() {
    for (loss, gain) in [
        (0, 1),
        (0, Q),
        (1, Q / 10),
        (Q / 10, 9 * Q / 10),
        (Q - 1, Q),
        (Q, Q),
    ] {
        let thresholds = cutoffs(gain, loss);
        let parameters = MatrixReputation {
            max_reputation_increase: Q,
            max_reputation_decrease: Q,
            ..MatrixReputation::default()
        };
        let mut last = (Q, 0);
        for accuracy in (0..=1000).map(|i| Q - Q * i / 1000) {
            let rates = math::reputation_rates(&parameters, accuracy, thresholds);
            assert!(rates.0 <= last.0 && rates.1 >= last.1);
            assert!(rates.0 <= Q && rates.1 <= Q);
            assert!(rates.0 == 0 || rates.1 == 0);
            last = rates;
        }
        assert_eq!(
            math::reputation_rates(&parameters, Q, thresholds),
            (if gain < Q { Q } else { 0 }, 0)
        );
        assert_eq!(
            math::reputation_rates(&parameters, 0, thresholds),
            (0, if loss > 0 { Q } else { 0 })
        );
        for accuracy in [loss, (loss + gain) / 2, gain] {
            assert_eq!(
                math::reputation_rates(&parameters, accuracy, thresholds),
                (0, 0)
            );
        }
        for accuracy in [0, Q / 2, Q] {
            for (max_gain, max_loss) in [(0, 0), (0, Q), (Q, 0)] {
                let rates = math::reputation_rates(
                    &MatrixReputation {
                        max_reputation_increase: max_gain,
                        max_reputation_decrease: max_loss,
                        ..parameters
                    },
                    accuracy,
                    thresholds,
                );
                if max_gain == 0 {
                    assert_eq!(rates.0, 0);
                }
                if max_loss == 0 {
                    assert_eq!(rates.1, 0);
                }
            }
        }
    }
}

fn accuracy_result(accuracies: &[Option<u128>]) -> MatrixResult {
    MatrixResult {
        outcome: MatrixOutcome::Accepted,
        revealed_nodes: accuracies.iter().filter(|a| a.is_some()).count() as u32,
        revealed_weight: 0,
        nodes: accuracies
            .iter()
            .enumerate()
            .map(|(index, accuracy)| {
                (
                    index as u32 + 1,
                    MatrixNodeResult {
                        accuracy: accuracy.unwrap_or(0),
                        has_accuracy_reference: accuracy.is_some(),
                        ..Default::default()
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn peer_relative_thresholds_exclude_self_and_handle_odd_even_and_tied_medians() {
    let mut round = pure_round(4);
    for (values, expected_loss) in [
        (
            vec![Some(Q / 10), Some(3 * Q / 10), Some(9 * Q / 10), Some(Q)],
            vec![
                (1, 8 * Q / 10),
                (2, 8 * Q / 10),
                (3, 2 * Q / 10),
                (4, 2 * Q / 10),
            ],
        ),
        (
            vec![Some(Q / 10), Some(3 * Q / 10), Some(9 * Q / 10), None],
            vec![(1, 5 * Q / 10), (2, 4 * Q / 10), (3, Q / 10)],
        ),
        (
            vec![Some(Q / 2), Some(Q / 2), Some(Q), Some(Q)],
            vec![
                (1, 9 * Q / 10),
                (2, 9 * Q / 10),
                (3, 4 * Q / 10),
                (4, 4 * Q / 10),
            ],
        ),
    ] {
        let actual: BTreeMap<_, _> = math::reputation_thresholds(&round, &accuracy_result(&values))
            .into_iter()
            .map(|(id, thresholds)| (id, thresholds.loss))
            .collect();
        assert_eq!(actual, expected_loss.into_iter().collect());
    }
    // Round down an even median before subtracting the absolute tolerance.
    round.reputation.reputation_accuracy_tolerance = 1;
    let result = accuracy_result(&[Some(0), Some(2), Some(3), None]);
    assert_eq!(math::reputation_thresholds(&round, &result)[&1].loss, 1);
}

#[test]
fn peer_relative_benchmark_includes_zero_accuracy_and_ignores_stake_ownership_and_missing_evidence()
{
    let mut round = pure_round(4);
    let result = accuracy_result(&[Some(0), Some(8 * Q / 10), Some(Q), None]);
    let expected = BTreeMap::from([
        (1, cutoffs(9 * Q / 10, 8 * Q / 10)),
        (2, cutoffs(9 * Q / 10, 4 * Q / 10)),
        (3, cutoffs(9 * Q / 10, 3 * Q / 10)),
    ]);
    assert_eq!(math::reputation_thresholds(&round, &result), expected);
    round.stake.weights = BTreeMap::from([(1, u128::MAX), (2, 0), (3, 0), (4, 0)]);
    round.stake.total_weight = u128::MAX;
    for node in &mut round.nodes {
        node.validator_id = 1;
    }
    assert_eq!(math::reputation_thresholds(&round, &result), expected);
    assert_eq!(
        math::reputation_thresholds(&round, &accuracy_result(&[Some(Q), None, None, None])),
        BTreeMap::from([(1, cutoffs(9 * Q / 10, 0))])
    );
    assert!(math::reputation_thresholds(&round, &accuracy_result(&[None; 4])).is_empty());
}

#[test]
fn peer_relative_thresholds_match_independent_peer_sorting_through_the_full_roster_bound() {
    let mut round = pure_round(DefaultMaxMatrixSubnetNodes::get());
    round.reputation.reputation_gain_min_accuracy = 1;
    for count in 0..=DefaultMaxMatrixSubnetNodes::get() as usize {
        let values: Vec<_> = (0..DefaultMaxMatrixSubnetNodes::get() as usize)
            .map(|i| (i < count).then_some((i as u128 % 7) * Q / 6))
            .collect();
        let result = accuracy_result(&values);
        for (factor, tolerance) in [(0, 0), (95 * Q / 100, Q / 10), (Q - 1, Q)] {
            round.reputation.reputation_gain_peer_factor = factor;
            round.reputation.reputation_accuracy_tolerance = tolerance;
            let expected: BTreeMap<_, _> = values
                .iter()
                .enumerate()
                .filter_map(|(i, a)| {
                    a.as_ref()?;
                    let mut peers: Vec<_> = values
                        .iter()
                        .enumerate()
                        .filter_map(|(j, value)| if i == j { None } else { *value })
                        .collect();
                    peers.sort();
                    let median = match peers.len() {
                        0 => 0,
                        n if n % 2 == 1 => peers[n / 2],
                        n => (peers[n / 2 - 1] + peers[n / 2]) / 2,
                    };
                    let loss = median.saturating_sub(tolerance);
                    Some((
                        i as u32 + 1,
                        cutoffs(1.max(factor * median / Q).max(loss), loss),
                    ))
                })
                .collect();
            assert_eq!(math::reputation_thresholds(&round, &result), expected);
            round.nodes.reverse();
            assert_eq!(math::reputation_thresholds(&round, &result), expected);
        }
    }
}

#[test]
fn equal_low_accuracy_and_small_differences_never_change_reputation() {
    let round = pure_round(3);
    for values in [
        [0, 0, 0],
        [Q / 10; 3],
        [3 * Q / 10; 3],
        [9 * Q / 10; 3],
        [3 * Q / 10, 29 * Q / 100, 28 * Q / 100],
    ] {
        let result = accuracy_result(&values.map(Some));
        let thresholds = math::reputation_thresholds(&round, &result);
        for (index, accuracy) in values.into_iter().enumerate() {
            assert_eq!(
                math::reputation_rates(
                    &round.reputation,
                    accuracy,
                    thresholds[&(index as u32 + 1)]
                ),
                (0, 0)
            );
        }
    }
}

#[test]
fn peer_relative_losses_start_strictly_beyond_tolerance_and_skip_missing_peers() {
    let round = pure_round(3);
    // Peers at 30% set a 20% cutoff. Exactly ten points below is still neutral.
    for (accuracy, loss) in [
        (Q / 5 + 1, 0),
        (Q / 5, 0),
        (Q / 5 - 2, 1),
        (Q / 10, Q / 20),
        (0, Q / 10),
    ] {
        let result = accuracy_result(&[Some(accuracy), Some(3 * Q / 10), Some(3 * Q / 10)]);
        let thresholds = math::reputation_thresholds(&round, &result)[&1];
        assert_eq!(thresholds, cutoffs(9 * Q / 10, Q / 5));
        assert_eq!(
            math::reputation_rates(&round.reputation, accuracy, thresholds),
            (0, loss)
        );
    }
    for accuracy in [0, Q / 10, 3 * Q / 10, Q] {
        let result = accuracy_result(&[Some(accuracy), None, None]);
        let thresholds = math::reputation_thresholds(&round, &result)[&1];
        assert_eq!(thresholds.loss, 0);
        assert_eq!(
            math::reputation_rates(&round.reputation, accuracy, thresholds).1,
            0
        );
    }
    // A very small configured tolerance must never make gain/loss ranges overlap.
    let mut round = round;
    round.reputation.reputation_accuracy_tolerance = 0;
    let result = accuracy_result(&[Some(Q), Some(Q), Some(Q)]);
    for thresholds in math::reputation_thresholds(&round, &result).values() {
        assert_eq!(*thresholds, cutoffs(Q, Q));
        assert_eq!(
            math::reputation_rates(&round.reputation, Q, *thresholds),
            (0, 0)
        );
    }
}

// Node 1 assesses only target 2, whose independent reference is Q. Its absolute
// error is exactly `distance`. Incoming assessments separately enable rewards.
fn reputation_rows(distance: u128) -> BTreeMap<u32, MatrixScores<Test>> {
    BTreeMap::from([
        (1, scores(&[(2, Q - distance)])),
        (2, scores(&[(1, Q)])),
        (3, scores(&[(1, 0), (2, Q)])),
        (4, scores(&[(1, 0), (2, Q)])),
    ])
}

fn governance_origin() -> RuntimeOrigin {
    RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5))
}

fn update_reputation_config(subnet: u32, reputation: MatrixReputation) -> DispatchResult {
    let owner = SubnetOwner::<Test>::get(subnet).unwrap();
    Network::owner_set_matrix_reputation(RuntimeOrigin::signed(owner), subnet, reputation)
}

#[test]
fn close_scorers_keep_reputation_while_the_accuracy_outlier_loses_once() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let round = round.as_mut().unwrap();
            round.nodes.retain(|node| node.id <= 3);
            round.immune_nodes.remove(&4);
            round.roster_hash = BlakeTwo256::hash_of(&round.nodes);
            round.stake.total_weight -= round.stake.weights.remove(&4).unwrap();
        });
        for node in 1..=3 {
            SubnetNodeReputation::<Test>::insert(subnet, node, 80 * Q / 100);
        }
        let rows = BTreeMap::from([
            (1, scores(&[(2, 2 * Q / 100), (3, 2 * Q / 100)])),
            (2, scores(&[(1, 3 * Q / 100), (3, 3 * Q / 100)])),
            (3, scores(&[(1, 3 * Q / 10), (2, 3 * Q / 10)])),
        ]);
        submit_rows(subnet, epoch, &rows);
        System::reset_events();
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        for (node, accuracy, reputation) in [
            (1, 843 * Q / 1000, 80 * Q / 100),
            (2, 854 * Q / 1000, 80 * Q / 100),
            (3, 6974 * Q / 10000, 794_538_410_153_640_616),
        ] {
            assert_eq!(result.nodes[&node].accuracy, accuracy);
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, node),
                Some(reputation)
            );
            assert!(!PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&node));
        }
        let events = System::events();
        let updates: Vec<_> = events
            .iter()
            .filter_map(|record| match &record.event {
                RuntimeEvent::Network(Event::NodeReputationUpdate { subnet_node_id, .. }) => {
                    Some(*subnet_node_id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(updates, vec![3]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(System::events(), events);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 3),
            Some(794_538_410_153_640_616)
        );
    });
}

#[test]
fn equally_poor_scorers_keep_reputation_at_settlement() {
    for (distance, accuracy) in [(2 * Q / 5, 36 * Q / 100), (Q / 2, 0)] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let round = round.as_mut().unwrap();
                round.nodes.retain(|node| node.id <= 3);
                round.immune_nodes.remove(&4);
                round.roster_hash = BlakeTwo256::hash_of(&round.nodes);
                round.stake.total_weight -= round.stake.weights.remove(&4).unwrap();
            });
            for node in 1..=3 {
                SubnetNodeReputation::<Test>::insert(subnet, node, 80 * Q / 100);
            }
            let low = Q / 10;
            let high = low + distance;
            submit_rows(
                subnet,
                epoch,
                &BTreeMap::from([
                    (1, scores(&[(2, low), (3, low)])),
                    (2, scores(&[(1, low), (3, high)])),
                    (3, scores(&[(1, high), (2, high)])),
                ]),
            );
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            for node in 1..=3 {
                assert!(result.nodes[&node].has_accuracy_reference);
                assert_eq!(result.nodes[&node].accuracy, accuracy);
                assert_eq!(
                    SubnetNodeReputation::<Test>::get(subnet, node),
                    Some(80 * Q / 100)
                );
            }
        });
    }
}

#[test]
fn accuracy_tolerance_changes_only_affect_rounds_after_owner_update_cooldown() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let initial = MatrixReputation::default();
        let updated = MatrixReputation {
            reputation_accuracy_tolerance: Q / 5,
            ..initial
        };
        assert_ok!(update_reputation_config(subnet, updated));
        for (round_epoch, parameters, expected) in [
            (epoch, initial, 794_666_666_666_666_668),
            (epoch + 1, updated, 80 * Q / 100),
        ] {
            if round_epoch > epoch {
                set_block_to_subnet_slot_epoch(round_epoch, subnet);
                Network::open_matrix_round(subnet, round_epoch);
            }
            MatrixRounds::<Test>::mutate(subnet, round_epoch, |round| {
                let round = round.as_mut().unwrap();
                assert_eq!(round.reputation, parameters);
                round.stake.total_weight -= round.stake.weights.insert(1, 0).unwrap();
            });
            let round = MatrixRounds::<Test>::get(subnet, round_epoch).unwrap();
            let mut rows: BTreeMap<_, _> = (1..=4).map(|id| (id, raw_row(&round, id, Q))).collect();
            rows.insert(1, raw_row(&round, 1, 8 * Q / 10));
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            submit_rows(subnet, round_epoch, &rows);
            Network::settle_matrix_round(subnet, round_epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, round_epoch).unwrap();
            assert_eq!(result.nodes[&1].accuracy, 84 * Q / 100);
            assert!((2..=4).all(|id| result.nodes[&id].accuracy == Q));
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
        }
    });
}

#[test]
fn peer_relative_reputation_settlement_matches_the_agreed_examples_once() {
    for (assessments, accuracy, expected) in [
        (vec![(2, Q)], Q, 84 * Q / 100),
        (
            vec![(2, 9 * Q / 10), (3, 9 * Q / 10), (4, 95 * Q / 100)],
            97 * Q / 100,
            816 * Q / 1000,
        ),
        (
            vec![(2, 95 * Q / 100), (3, 85 * Q / 100)],
            95 * Q / 100,
            80 * Q / 100,
        ),
        (vec![(2, 0)], 0, 72 * Q / 100),
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            // A zero-weight scorer can be evaluated without shifting peers' own accuracy.
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let stake = &mut round.as_mut().unwrap().stake;
                stake.total_weight -= stake.weights.insert(1, 0).unwrap();
            });
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            let mut rows: BTreeMap<_, _> = (1..=4).map(|id| (id, raw_row(&round, id, Q))).collect();
            rows.insert(1, scores(&assessments));
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            submit_rows(subnet, epoch, &rows);
            System::reset_events();
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.nodes[&1].accuracy, accuracy);
            assert!((2..=4).all(|id| result.nodes[&id].accuracy == Q));
            assert_eq!(math::reputation_thresholds(&round, &result)[&1], cutoffs(95 * Q / 100, 90 * Q / 100));
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            let events = System::events();
            let updates = events.iter().filter(|record| matches!(
                &record.event,
                RuntimeEvent::Network(Event::NodeReputationUpdate { subnet_id, subnet_node_id: 1, .. }) if *subnet_id == subnet
            )).count();
            assert_eq!(updates, usize::from(expected != 80 * Q / 100));
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            assert_eq!(System::events(), events);
        });
    }
}

#[test]
fn peer_relative_gains_precede_service_penalties_and_the_cap_uses_starting_reputation() {
    // Received-performance penalty, low-weight penalty, max loss, max gain, starting, final.
    for (absent, low_weight, maximum_loss, maximum_gain, start, expected) in [
        (true, false, Q / 10, Q / 20, 80 * Q / 100, 756 * Q / 1000),
        (false, true, Q / 10, Q / 20, 80 * Q / 100, 756 * Q / 1000),
        (true, true, Q / 10, Q / 20, 80 * Q / 100, 72 * Q / 100),
        (true, true, 0, Q / 20, 80 * Q / 100, 80 * Q / 100),
        (false, false, Q / 10, 0, 80 * Q / 100, 80 * Q / 100),
        (true, false, Q / 10, Q / 20, 99 * Q / 100, 90 * Q / 100),
        (true, true, Q / 10, 0, 11, 10), // Loss budget is floored; fractional atoms cannot be lost.
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let round = round.as_mut().unwrap();
                round.reputation.max_reputation_decrease = maximum_loss;
                round.reputation.max_reputation_increase = maximum_gain;
                round.policy.min_subnet_node_reputation = 0;
                round.policy.min_weight_decrease_reputation_threshold =
                    if low_weight { Q } else { 0 };
                round.policy.reputation_factors.absent_decrease = Q / 10;
                round.policy.reputation_factors.below_min_weight_decrease = Q / 10;
            });
            let mut rows = reputation_rows(0);
            if absent {
                rows.insert(2, scores(&[(1, 0)]));
            }
            SubnetNodeReputation::<Test>::insert(subnet, 1, start);
            submit_rows(subnet, epoch, &rows);
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.nodes[&1].accuracy, Q);
            assert_eq!(result.nodes[&1].performance == 0, absent);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
        });
    }
}

#[test]
fn peer_relative_cap_applies_to_service_only_nodes_and_can_disable_all_decreases() {
    for maximum_loss in [0, Q / 10, Q] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = mature_fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let round = round.as_mut().unwrap();
                round.reputation.max_reputation_decrease = maximum_loss;
                round.policy.reputation_factors.absent_decrease = Q;
                round.policy.reputation_factors.below_min_weight_decrease = Q;
                round.policy.min_weight_decrease_reputation_threshold = Q;
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            submit_rows(subnet, epoch, &BTreeMap::from([(2, scores(&[(1, 0)]))]));
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert!(!result.nodes[&1].has_accuracy_reference);
            assert!(result.nodes[&1].has_received_assessment);
            let expected = 80 * Q / 100 - 80 * maximum_loss / 100;
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            assert_eq!(
                PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1),
                maximum_loss == Q
            );
        });
    }
}

#[test]
fn live_reputation_and_removal_state_do_not_rewrite_the_frozen_benchmark() {
    let settle = |exclude_peers: bool, missing_reputation: bool| {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                round
                    .as_mut()
                    .unwrap()
                    .reputation
                    .reputation_gain_min_accuracy = Q / 10;
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            submit_rows(subnet, epoch, &reputation_rows(Q / 20));
            if exclude_peers {
                PendingAdmittedNodeRemovals::<Test>::mutate(subnet, |nodes| {
                    nodes.try_insert(3).unwrap();
                });
                if missing_reputation {
                    SubnetNodeReputation::<Test>::remove(subnet, 4);
                } else {
                    SubnetNodeReputation::<Test>::insert(subnet, 4, 1);
                }
            }
            Network::settle_matrix_round(subnet, epoch + 1);
            if missing_reputation {
                assert!(!SubnetNodeReputation::<Test>::contains_key(subnet, 4));
            }
            (
                SubnetNodeReputation::<Test>::get(subnet, 1),
                MatrixResults::<Test>::get(subnet, epoch),
            )
        })
    };
    let baseline = settle(false, false);
    for missing_reputation in [false, true] {
        assert_eq!(baseline, settle(true, missing_reputation));
    }
}

#[test]
fn accuracy_reputation_settlement_uses_separate_gain_and_loss_cutoffs_once() {
    for (distance, accuracy, expected) in [
        (0, Q, 84 * Q / 100),
        (Q / 20, 99 * Q / 100, 836 * Q / 1000),
        (Q / 10, 96 * Q / 100, 824 * Q / 1000),
        (2 * Q / 5, 36 * Q / 100, 80 * Q / 100),
        (Q / 2, 0, 72 * Q / 100),
        (Q, 0, 80 * Q / 100),
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            submit_rows(subnet, epoch, &reputation_rows(distance));
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            assert!(result.nodes[&1].has_accuracy_reference);
            assert_eq!(result.nodes[&1].accuracy, accuracy);
            assert!(result.nodes[&1].performance > 0);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
        });
    }
}

#[test]
fn low_turnout_uses_peer_evidence_without_an_absolute_accuracy_loss_floor() {
    for (distance, accuracy, expected) in [
        (0, Q, 84 * Q / 100),
        (2 * Q / 5, 36 * Q / 100, 80 * Q / 100),
        (Q, 0, 80 * Q / 100),
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let policy = &mut round.as_mut().unwrap().policy;
                // Isolate accuracy from the separate received-performance and weight penalties.
                policy.reputation_factors.absent_decrease = 0;
                policy.min_weight_decrease_reputation_threshold = 0;
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            let mut rows = reputation_rows(distance);
            rows.retain(|id, _| *id == 1 || *id == 3);
            submit_rows(subnet, epoch, &rows);
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            assert_eq!(result.nodes[&1].accuracy, accuracy);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
        });
    }
}

#[test]
fn peer_relative_reputation_caps_total_losses_before_removal() {
    for (distance, previous, min_reputation, minimum_weight, expected) in [
        (0, 99 * Q / 100, 0, 0, Q), // Gain clamps at full reputation.
        (0, 0, 0, 0, 0),            // A proportional gain cannot resurrect zero reputation.
        (Q, 80 * Q / 100, 75 * Q / 100, 0, 72 * Q / 100), // Removal threshold.
        (Q, 80 * Q / 100, 70 * Q / 100, Q, 72 * Q / 100), // Cap prevents removal despite stacked penalties.
        (0, 5 * Q / 100, Q / 10, 0, 5 * Q / 100),         // Below-minimum nodes cannot recover.
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = mature_fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let round = round.as_mut().unwrap();
                round.stake.total_weight -= round.stake.weights.insert(1, 0).unwrap();
                let policy = &mut round.policy;
                policy.min_subnet_node_reputation = min_reputation;
                policy.min_weight_decrease_reputation_threshold = minimum_weight;
                policy.reputation_factors.below_min_weight_decrease = Q / 10;
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, previous);
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            let mut rows: BTreeMap<_, _> = (1..=4).map(|id| (id, raw_row(&round, id, Q))).collect();
            rows.insert(1, scores(&[(2, Q - distance)]));
            submit_rows(subnet, epoch, &rows);
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            assert_eq!(
                PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1),
                expected < min_reputation
            );
        });
    }
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = mature_fixture();
        let mut rows = reputation_rows(Q);
        // Remove all received performance for node 1 without changing its reference.
        rows.insert(2, normalized(&[(1, 0), (3, Q), (4, 0)]));
        SubnetNodeReputation::<Test>::insert(subnet, 1, Q);
        submit_rows(subnet, epoch, &rows);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.nodes[&1].performance, 0);
        // Maximum accuracy loss and absence loss cannot exceed the total-round cap.
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(9 * Q / 10)
        );
    });
}

#[test]
fn unusable_reference_does_not_count_as_maximum_disagreement_or_earn_a_gain() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let mut rows = reputation_rows(0);
        for node in 2..=4 {
            rows.insert(node, scores(&[(1, Q)]));
        }
        // Other nodes assess only node 1, leaving its target 2 without a reference.
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        submit_rows(subnet, epoch, &rows);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(result.nodes[&1].accuracy, 0);
        assert!(!result.nodes[&1].has_accuracy_reference);
        assert!(result.nodes[&1].performance > 0);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(80 * Q / 100)
        );
    });
}

#[test]
fn cancelled_rounds_do_not_penalize_missing_reveals() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        LastNetworkUnpauseBlock::<Test>::put(
            MatrixRounds::<Test>::get(subnet, epoch)
                .unwrap()
                .start_block,
        );
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Cancelled
        );
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(80 * Q / 100)
        );
    });
}

#[test]
fn matrix_reputation_config_is_validated_and_frozen_for_each_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let initial = MatrixRounds::<Test>::get(subnet, epoch).unwrap().reputation;
        for (minimum, decrease, increase) in [
            (0, 0, 0),
            (Q, 0, 0),
            (u128::MAX, 0, 0),
            (Q / 2, Q + 1, 0),
            (Q / 2, 0, Q + 1),
        ] {
            assert_noop!(
                update_reputation_config(
                    subnet,
                    MatrixReputation {
                        reputation_gain_min_accuracy: minimum,
                        max_reputation_decrease: decrease,
                        max_reputation_increase: increase,
                        ..initial
                    }
                ),
                Error::<Test>::InvalidPercent
            );
        }
        let updated = MatrixReputation {
            reputation_gain_min_accuracy: 80 * Q / 100,
            reputation_gain_peer_factor: 90 * Q / 100,
            reputation_accuracy_tolerance: Q / 5,
            max_reputation_decrease: Q / 20,
            max_reputation_increase: Q / 50,
            ..initial
        };
        assert_ok!(update_reputation_config(subnet, updated));
        assert_eq!(SubnetMatrixReputation::<Test>::get(subnet), updated);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch).unwrap().reputation,
            initial
        );
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        submit_rows(subnet, epoch, &reputation_rows(0));
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(84 * Q / 100)
        );
        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .reputation,
            updated
        );
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        assert_ok!(update_reputation_config(subnet, initial));
        assert_eq!(SubnetMatrixReputation::<Test>::get(subnet), initial);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .reputation,
            updated
        );
        submit_rows(subnet, epoch + 1, &reputation_rows(0));
        Network::settle_matrix_round(subnet, epoch + 2);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(8568 * Q / 10000)
        );
    });
}

#[test]
fn peer_relative_reputation_thresholds_and_total_loss_limit_use_round_snapshots() {
    let initial = MatrixReputation::default();
    // Later owner changes must affect only new rounds. Keep the same raw
    // accuracy (97%), perfect peers and starting reputation (80%) in both rounds.
    for (updated, service_penalties, expected_current, expected_next) in [
        (
            MatrixReputation {
                reputation_gain_min_accuracy: 97 * Q / 100,
                ..initial
            },
            false,
            816 * Q / 1000, // Original 95% threshold: 2% gain.
            80 * Q / 100,   // New 97% threshold: neutral.
        ),
        (
            MatrixReputation {
                reputation_gain_peer_factor: 0,
                ..initial
            },
            false,
            816 * Q / 1000,
            828 * Q / 1000, // Absolute 90% floor: 3.5% gain.
        ),
        (
            MatrixReputation {
                max_reputation_decrease: 0,
                ..initial
            },
            true,
            72 * Q / 100, // Original cap permits a total loss of 10%.
            80 * Q / 100, // New zero cap prevents a net loss from service penalties.
        ),
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            assert_ok!(Network::set_matrix_reputation_bounds(
                governance_origin(),
                full_reputation_bounds()
            ));
            assert_ok!(update_reputation_config(subnet, updated));
            for (round_epoch, expected) in [(epoch, expected_current), (epoch + 1, expected_next)] {
                if round_epoch > epoch {
                    set_block_to_subnet_slot_epoch(round_epoch, subnet);
                    Network::open_matrix_round(subnet, round_epoch);
                }
                MatrixRounds::<Test>::mutate(subnet, round_epoch, |round| {
                    let round = round.as_mut().unwrap();
                    assert_eq!(
                        round.reputation,
                        if round_epoch == epoch {
                            initial
                        } else {
                            updated
                        }
                    );
                    // Node 1's scores must not change its peers' perfect accuracy.
                    round.stake.total_weight -= round.stake.weights.insert(1, 0).unwrap();
                    if service_penalties {
                        round.policy.min_weight_decrease_reputation_threshold = Q;
                        round.policy.reputation_factors.absent_decrease = Q / 10;
                        round.policy.reputation_factors.below_min_weight_decrease = Q / 10;
                    }
                });
                let round = MatrixRounds::<Test>::get(subnet, round_epoch).unwrap();
                let mut rows: BTreeMap<_, _> =
                    (1..=4).map(|id| (id, raw_row(&round, id, Q))).collect();
                if service_penalties {
                    for row in rows.values_mut() {
                        for score in row.iter_mut().filter(|score| score.subnet_node_id == 1) {
                            score.score = 0;
                        }
                    }
                }
                rows.insert(
                    1,
                    scores(&[(2, 9 * Q / 10), (3, 9 * Q / 10), (4, 95 * Q / 100)]),
                );
                SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
                submit_rows(subnet, round_epoch, &rows);
                Network::settle_matrix_round(subnet, round_epoch + 1);
                let result = MatrixResults::<Test>::get(subnet, round_epoch).unwrap();
                assert_eq!(result.nodes[&1].accuracy, 97 * Q / 100);
                assert!((2..=4).all(|id| result.nodes[&id].accuracy == Q));
                assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(expected));
            }
        });
    }
}

#[test]
fn malformed_matrix_parameters_cancel_the_round_without_reputation_changes() {
    for invalid in [
        MatrixParameters {
            accuracy_error_threshold: 0,
            ..DefaultMatrixConfig::<Test>::get()
        },
        MatrixParameters {
            accuracy_error_threshold: Q + 1,
            ..DefaultMatrixConfig::<Test>::get()
        },
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            submit(subnet, epoch, &[1, 2, 3, 4]);
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                round.as_mut().unwrap().parameters = invalid
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::Cancelled
            );
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 1),
                Some(80 * Q / 100)
            );
        });
    }
}

#[test]
fn global_matrix_config_is_independent_of_subnet_registration() {
    new_test_ext().execute_with(|| {
        increase_epochs(50);
        RequireSubnetRegistrationWhitelist::<Test>::put(false);
        let owner = account(777);
        drop(Balances::deposit_creating(&owner, 1_000_000 * Q));
        let mut data = default_registration_subnet_data(
            0,
            MaxAttestationSubnetNodes::<Test>::get(),
            b"matrix-config".to_vec(),
            0,
            4,
        );
        data.consensus_mechanism = ConsensusMechanism::Matrix;
        assert_ok!(Network::register_subnet(
            RuntimeOrigin::signed(owner),
            u128::MAX,
            data
        ));
        let subnet = TotalSubnetUids::<Test>::get();
        let parameters = MatrixParameters {
            accuracy_weight: Q / 4,
            ..DefaultMatrixConfig::<Test>::get()
        };
        assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
        assert_eq!(MatrixConfig::<Test>::get(), parameters);
        System::assert_last_event(Event::<Test>::MatrixConfigUpdated { parameters }.into());
    });
}

#[test]
fn worker_performance_does_not_grant_accuracy_reputation_without_a_score_row() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::remove(subnet, epoch);
        Network::open_matrix_round(subnet, epoch);
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let previous = 80 * Q / 100;
        SubnetNodeReputation::<Test>::insert(subnet, 4, previous);
        submit(subnet, epoch, &[1, 2, 3]);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert!(!result.nodes[&4].has_accuracy_reference);
        assert!(result.nodes[&4].performance > 0);
        assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 4), Some(previous));
    });
}

#[test]
fn missing_weighted_assessments_preserve_reputation() {
    for zero_stake_reveals in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::remove(subnet, epoch);
            Network::open_matrix_round(subnet, epoch);
            SubnetNodeReputation::<Test>::insert(subnet, 4, 80 * Q / 100);
            if zero_stake_reveals {
                MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                    let round = round.as_mut().unwrap();
                    round
                        .stake
                        .weights
                        .values_mut()
                        .for_each(|weight| *weight = 0);
                    round.stake.total_weight = 0;
                });
                submit(subnet, epoch, &[1, 2, 3]);
            }
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 4),
                Some(80 * Q / 100)
            );
            assert!(!SubnetNodeProbationProgress::<Test>::contains_key(
                subnet, 4
            ));
        });
    }
}

#[test]
fn missing_and_abstaining_rows_earn_performance_rewards_without_nonparticipation_penalties() {
    for abstain in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                let policy = &mut round.as_mut().unwrap().policy;
                policy.min_weight_decrease_reputation_threshold = 0;
            });
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            let mut rows: BTreeMap<_, _> = (1..=3).map(|id| (id, raw_row(&round, id, 1))).collect();
            if abstain {
                rows.insert(4, MatrixScores::<Test>::default());
            }
            SubnetNodeReputation::<Test>::insert(subnet, 4, 80 * Q / 100);
            let before = NodeSubnetStake::<Test>::get(4, subnet);
            submit_rows(subnet, epoch, &rows);
            Network::settle_matrix_round(subnet, epoch + 1);
            let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(result.outcome, MatrixOutcome::Accepted);
            assert!(!result.nodes[&4].has_accuracy_reference);
            assert!(result.nodes[&4].performance > 0);
            assert!(result.nodes[&4].weight > 0);
            assert!(NodeSubnetStake::<Test>::get(4, subnet) > before);
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 4),
                Some(80 * Q / 100)
            );
        });
    }
}

#[test]
fn governance_validates_every_matrix_policy_field_without_writes() {
    new_test_ext().execute_with(|| {
        let initial = MatrixConfig::<Test>::get();
        let mut invalids = Vec::new();
        macro_rules! invalid {
            ($field:ident, $value:expr) => {
                invalids.push(MatrixParameters {
                    $field: $value,
                    ..initial
                });
            };
        }
        invalid!(accuracy_weight, Q + 1);
        invalid!(accuracy_error_threshold, 0);
        invalid!(accuracy_error_threshold, Q + 1);
        invalid!(accuracy_error_threshold, u128::MAX);
        invalid!(commit_phase_percentage, 0);
        invalid!(commit_phase_percentage, Q);
        for parameters in invalids {
            assert_noop!(
                Network::set_matrix_config(governance_origin(), parameters),
                Error::<Test>::InvalidPercent
            );
        }
        assert_noop!(
            Network::set_matrix_config(
                governance_origin(),
                MatrixParameters {
                    commit_phase_percentage: 1,
                    ..initial
                }
            ),
            Error::<Test>::InvalidMatrixEpochLength
        );
        assert_eq!(MatrixConfig::<Test>::get(), initial);
        for threshold in [1, Q] {
            let parameters = MatrixParameters {
                accuracy_error_threshold: threshold,
                ..initial
            };
            assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
            assert_eq!(MatrixConfig::<Test>::get(), parameters);
        }
        // Governance is network-wide and does not require any subnet to exist.
        let parameters = MatrixParameters {
            accuracy_weight: 0,
            ..initial
        };
        assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
        assert_eq!(MatrixConfig::<Test>::get(), parameters);
    });
}

#[test]
fn linear_reputation_rates_round_down_without_rounding_the_ratio_first() {
    let parameters = MatrixReputation {
        max_reputation_increase: Q,
        max_reputation_decrease: Q,
        ..MatrixReputation::default()
    };
    assert_eq!(
        math::reputation_rates(&parameters, Q - 2, cutoffs(Q - 3, 0)),
        (Q / 3, 0)
    );
    assert_eq!(
        math::reputation_rates(&parameters, 2, cutoffs(Q - 1, 3)),
        (0, Q / 3)
    );
    let tiny = MatrixReputation {
        max_reputation_increase: 1,
        max_reputation_decrease: 1,
        ..parameters
    };
    assert_eq!(
        math::reputation_rates(&tiny, Q - 1, cutoffs(Q / 2, 0)),
        (0, 0)
    );
    assert_eq!(
        math::reputation_rates(&tiny, 1, cutoffs(Q - 1, Q / 2)),
        (0, 0)
    );
    assert_eq!(math::reputation_rates(&tiny, Q, cutoffs(Q - 1, 0)), (1, 0));
    assert_eq!(math::reputation_rates(&tiny, 0, cutoffs(Q - 1, 1)), (0, 1));
}

#[test]
fn global_timing_and_population_limits_are_used_by_new_rounds() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let initial = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let parameters = MatrixParameters {
            commit_phase_percentage: Q / 4,
            ..initial.parameters
        };
        assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
        assert_ok!(Network::set_subnet_node_limits(
            governance_origin(),
            3,
            256,
            3
        ));
        assert_eq!(Network::subnet_node_capacity(subnet), 3);
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), initial);
        // Lowering admission capacity does not invalidate already-admitted nodes.
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(next.nodes.len(), 4);
        assert_eq!(next.reveal_block - next.start_block, EpochLength::get() / 4);
        assert_eq!(next.parameters, parameters);
        assert_ok!(Network::set_subnet_node_limits(
            governance_origin(),
            5,
            256,
            6
        ));
        assert_eq!(Network::subnet_node_capacity(subnet), 6);
        assert_eq!(
            Network::can_subnet_be_active(subnet),
            (false, Some(SubnetRemovalReason::MinSubnetNodes))
        );
        Network::open_matrix_round(subnet, epoch + 2);
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 2));
    });
}

fn full_reputation_bounds() -> MatrixReputationBounds {
    MatrixReputationBounds {
        min: MatrixReputation {
            reputation_gain_min_accuracy: 1,
            reputation_gain_peer_factor: 0,
            reputation_accuracy_tolerance: 0,
            max_reputation_decrease: 0,
            max_reputation_increase: 0,
        },
        max: MatrixReputation {
            reputation_gain_min_accuracy: Q - 1,
            reputation_gain_peer_factor: Q - 1,
            reputation_accuracy_tolerance: Q,
            max_reputation_decrease: Q,
            max_reputation_increase: Q,
        },
    }
}

#[test]
fn matrix_reputation_authority_is_separate_from_algorithm_and_bounds() {
    new_test_ext().execute_with(|| {
        let (subnet, _) = fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        let reputation = MatrixReputation::default();
        for (index, origin) in [
            RuntimeOrigin::signed(account(98765)),
            RuntimeOrigin::root(),
            governance_origin(),
        ]
        .into_iter()
        .enumerate()
        {
            let expected = if index == 0 {
                Error::<Test>::NotSubnetOwner.into()
            } else {
                sp_runtime::DispatchError::BadOrigin
            };
            assert_noop!(
                Network::owner_set_matrix_reputation(origin, subnet, reputation),
                expected
            );
        }
        for origin in [
            RuntimeOrigin::signed(owner.clone()),
            RuntimeOrigin::root(),
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
        ] {
            assert_noop!(
                Network::set_matrix_reputation_bounds(
                    origin.clone(),
                    MatrixReputationBounds::default()
                ),
                sp_runtime::DispatchError::BadOrigin
            );
            assert_noop!(
                Network::set_matrix_config(origin, DefaultMatrixConfig::<Test>::get()),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        assert_ok!(update_reputation_config(subnet, reputation));
        assert_noop!(
            Network::owner_set_matrix_reputation(
                RuntimeOrigin::signed(owner.clone()),
                u32::MAX,
                reputation
            ),
            Error::<Test>::NotSubnetOwner
        );
        SubnetsData::<Test>::mutate(subnet, |value| {
            value.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Attestation
        });
        assert_noop!(
            update_reputation_config(subnet, reputation),
            Error::<Test>::InvalidConsensusMechanism
        );
        SubnetsData::<Test>::mutate(subnet, |value| {
            value.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Matrix
        });
        NetworkPaused::<Test>::put(true);
        assert!(update_reputation_config(subnet, reputation).is_err());
    });
}

#[test]
fn owner_reputation_limits_are_inclusive_and_enforced_for_every_field() {
    new_test_ext().execute_with(|| {
        let (subnet, _) = fixture();
        let bounds = MatrixReputationLimits::<Test>::get();
        let initial = MatrixReputation::default();
        assert!(bounds.contains(&initial));
        macro_rules! check {
            ($field:ident) => {{
                for value in [bounds.min.$field, bounds.max.$field] {
                    assert_ok!(update_reputation_config(
                        subnet,
                        MatrixReputation {
                            $field: value,
                            ..initial
                        }
                    ));
                }
                let mut rejected = vec![bounds.max.$field + 1];
                if bounds.min.$field > 0 {
                    rejected.push(bounds.min.$field - 1);
                }
                for value in rejected {
                    let policy = MatrixReputation {
                        $field: value,
                        ..initial
                    };
                    let expected = if policy.is_valid() {
                        Error::<Test>::MatrixReputationOutOfBounds
                    } else {
                        Error::<Test>::InvalidPercent
                    };
                    assert_noop!(update_reputation_config(subnet, policy), expected);
                }
            }};
        }
        check!(reputation_gain_min_accuracy);
        check!(reputation_gain_peer_factor);
        check!(reputation_accuracy_tolerance);
        check!(max_reputation_decrease);
        check!(max_reputation_increase);
    });
}

#[test]
fn collective_reputation_bounds_validate_every_range_without_subnet_scans() {
    new_test_ext().execute_with(|| {
        System::set_block_number(1);
        let initial = MatrixReputationLimits::<Test>::get();
        macro_rules! inverted {
            ($field:ident) => {{
                let mut bounds = initial;
                bounds.min.$field = bounds.max.$field + 1;
                assert_noop!(
                    Network::set_matrix_reputation_bounds(governance_origin(), bounds),
                    Error::<Test>::InvalidMatrixReputationBounds
                );
            }};
        }
        inverted!(reputation_gain_min_accuracy);
        inverted!(reputation_gain_peer_factor);
        inverted!(reputation_accuracy_tolerance);
        inverted!(max_reputation_decrease);
        inverted!(max_reputation_increase);
        for (minimum, maximum) in [(0, Q / 2), (Q / 2, Q)] {
            let mut bounds = initial;
            bounds.min.reputation_gain_min_accuracy = minimum;
            bounds.max.reputation_gain_min_accuracy = maximum;
            assert_noop!(
                Network::set_matrix_reputation_bounds(governance_origin(), bounds),
                Error::<Test>::InvalidMatrixReputationBounds
            );
        }
        assert_eq!(MatrixReputationLimits::<Test>::get(), initial);
        assert_ok!(Network::set_matrix_reputation_bounds(
            governance_origin(),
            full_reputation_bounds()
        ));
        let fixed = MatrixReputationBounds {
            min: initial.min,
            max: initial.min,
        };
        assert_ok!(Network::set_matrix_reputation_bounds(
            governance_origin(),
            fixed
        ));
        // Fresh subnet defaults must obey current limits even when those exclude compiled defaults.
        assert_eq!(Network::matrix_reputation(9999), Some(initial.min));
        System::assert_last_event(
            Event::<Test>::MatrixReputationBoundsUpdated { bounds: fixed }.into(),
        );
    });
}

#[test]
fn tightened_collective_bounds_apply_to_current_policy_but_not_open_rounds() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let requested = MatrixReputation {
            reputation_accuracy_tolerance: Q / 5,
            ..MatrixReputation::default()
        };
        assert_ok!(update_reputation_config(subnet, requested));
        let mut bounds = MatrixReputationLimits::<Test>::get();
        bounds.max.reputation_accuracy_tolerance = 7 * Q / 100;
        bounds.max.max_reputation_increase = Q / 100;
        assert_ok!(Network::set_matrix_reputation_bounds(
            governance_origin(),
            bounds
        ));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), old_round);
        assert_noop!(
            update_reputation_config(subnet, requested),
            Error::<Test>::MatrixReputationOutOfBounds
        );
        assert_eq!(
            Network::matrix_reputation(subnet)
                .unwrap()
                .reputation_accuracy_tolerance,
            7 * Q / 100
        );
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        submit(subnet, epoch, &[1, 2, 3, 4]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(84 * Q / 100)
        );
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(next.reputation.reputation_accuracy_tolerance, 7 * Q / 100);
        assert_eq!(next.reputation.max_reputation_increase, Q / 100);
        assert_eq!(next.parameters, old_round.parameters);
        // Requested values are retained; effective policy is the bounded snapshot.
        assert_eq!(SubnetMatrixReputation::<Test>::get(subnet), requested);
    });
}

#[test]
fn owner_matrix_reputation_updates_immediately_and_is_removed_with_subnet() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let initial = MatrixReputation::default();
        let updated = MatrixReputation {
            reputation_accuracy_tolerance: Q / 5,
            ..initial
        };
        assert_ok!(update_reputation_config(subnet, updated));
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        System::assert_last_event(
            Event::<Test>::MatrixReputationUpdated {
                subnet_id: subnet,
                owner: owner.clone(),
                reputation: updated,
            }
            .into(),
        );
        assert_eq!(Network::matrix_reputation(subnet), Some(updated));
        assert_eq!(Network::matrix_reputation(subnet + 1), Some(initial));
        // Repeated updates in the same epoch replace current configuration immediately.
        let replacement = MatrixReputation {
            reputation_accuracy_tolerance: 15 * Q / 100,
            ..initial
        };
        assert_ok!(update_reputation_config(subnet, replacement));
        assert_eq!(Network::matrix_reputation(subnet), Some(replacement));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), old_round);
        Network::open_matrix_round(subnet, epoch);
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), old_round);
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1)
                .unwrap()
                .reputation,
            replacement
        );
        // Canonical ownership controls the setter.
        SubnetOwner::<Test>::insert(subnet, account(98765));
        assert_noop!(
            Network::owner_set_matrix_reputation(RuntimeOrigin::signed(owner), subnet, initial),
            Error::<Test>::NotSubnetOwner
        );
        Network::do_remove_subnet(subnet, SubnetRemovalReason::Owner);
        Network::cleanup_removed_subnets(&mut WeightMeter::new());
        assert!(!SubnetMatrixReputation::<Test>::contains_key(subnet));
    });
}

#[test]
fn matrix_shared_policy_updates_are_immediate_and_open_rounds_remain_frozen() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        let origin = RuntimeOrigin::signed(owner.clone());
        let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let min_reputation = MaxMinSubnetNodeReputation::<Test>::get();
        let min_weight = MaxSubnetNodeMinWeightDecreaseReputationThreshold::<Test>::get();
        assert_ok!(Network::owner_update_min_subnet_node_reputation(
            origin.clone(),
            subnet,
            min_reputation
        ));
        assert_ok!(
            Network::owner_update_subnet_node_min_weight_decrease_reputation_threshold(
                origin.clone(),
                subnet,
                min_weight
            )
        );
        let factor = MaxNodeReputationFactor::<Test>::get();
        assert_ok!(Network::owner_update_reputation_factors(
            origin.clone(),
            subnet,
            SubnetReputationFactorUpdates {
                absent_decrease: Some(factor),
                ..Default::default()
            }
        ));
        assert_ok!(Network::owner_update_reputation_factors(
            origin.clone(),
            subnet,
            SubnetReputationFactorUpdates {
                below_min_weight_decrease: Some(factor),
                ..Default::default()
            }
        ));
        // Keep the existing financial update-rate guard, but remove activation scheduling.
        SubnetDelegateStakeRewardsUpdatePeriod::<Test>::put(0);
        let rate = SubnetDelegateStakeRewardsPercentage::<Test>::get(subnet)
            + MaxSubnetDelegateStakeRewardsPercentageChange::<Test>::get();
        assert_ok!(Network::owner_update_delegate_stake_percentage(
            origin.clone(),
            subnet,
            rate
        ));
        assert_noop!(
            Network::owner_update_delegate_stake_percentage(origin, subnet, rate),
            Error::<Test>::DelegateStakePercentageUpdateTooSoon
        );
        assert!(!SubnetReputationFactorsConfig::<Test>::contains_key(subnet));
        let current = Network::matrix_policy_snapshot(subnet);
        assert_eq!(current.min_subnet_node_reputation, min_reputation);
        assert_eq!(current.min_weight_decrease_reputation_threshold, min_weight);
        assert_eq!(current.subnet_delegate_stake_rewards_percentage, rate);
        assert_eq!(
            current.reputation_factors,
            MatrixServiceReputationFactors {
                absent_decrease: factor,
                below_min_weight_decrease: factor,
            }
        );
        let info = Network::get_subnet_info(subnet).unwrap();
        assert_eq!(info.absent_decrease_reputation_factor, factor);
        assert_eq!(info.included_increase_reputation_factor, 0);
        assert_eq!(info.probation_rounds, 0);
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), old_round);
        // Settlement still uses the old policy, including its old minimum reputation.
        SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
        submit(subnet, epoch, &[1, 2, 3, 4]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(84 * Q / 100)
        );
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap().policy,
            current
        );
        Network::do_remove_subnet(subnet, SubnetRemovalReason::Owner);
        Network::cleanup_removed_subnets(&mut WeightMeter::new());
        assert!(!SubnetMatrixServiceReputationFactors::<Test>::contains_key(
            subnet
        ));
    });
}

#[test]
fn malformed_reputation_snapshots_cancel_and_invalid_limits_prevent_new_rounds() {
    for invalid in [
        MatrixReputation {
            reputation_gain_min_accuracy: 0,
            ..MatrixReputation::default()
        },
        MatrixReputation {
            reputation_gain_peer_factor: Q,
            ..MatrixReputation::default()
        },
        MatrixReputation {
            reputation_accuracy_tolerance: Q + 1,
            ..MatrixReputation::default()
        },
        MatrixReputation {
            max_reputation_decrease: Q + 1,
            ..MatrixReputation::default()
        },
        MatrixReputation {
            max_reputation_increase: Q + 1,
            ..MatrixReputation::default()
        },
    ] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            assert_noop!(
                update_reputation_config(subnet, invalid),
                Error::<Test>::InvalidPercent
            );
            submit(subnet, epoch, &[1, 2, 3, 4]);
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                round.as_mut().unwrap().reputation = invalid
            });
            SubnetNodeReputation::<Test>::insert(subnet, 1, 80 * Q / 100);
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::Cancelled
            );
            assert_eq!(
                SubnetNodeReputation::<Test>::get(subnet, 1),
                Some(80 * Q / 100)
            );
            MatrixReputationLimits::<Test>::mutate(|limits| limits.min = invalid);
            Network::open_matrix_round(subnet, epoch + 1);
            assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
        });
    }
}

#[test]
fn admission_limit_updates_preserve_committed_scores_and_open_round_settlement() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let rows = uniform(&round);
        for (&id, row) in &rows {
            let hotkey = Network::get_subnet_node_associated_hotkey(subnet, id).unwrap();
            let hash = Network::matrix_commitment(subnet, epoch, id, &round, row, &[id as u8; 32]);
            assert_ok!(Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                id,
                hash
            ));
        }
        let full_row = raw_row(
            &pure_round(NetworkMaxMatrixSubnetNodesUpperBound::get()),
            1,
            Q / 2,
        );
        MatrixRows::<Test>::insert((999, epoch, 1), &full_row);
        assert_ok!(Network::set_subnet_node_limits(
            governance_origin(),
            3,
            256,
            3
        ));
        // Historical storage must decode even when its row is longer than the new admission cap.
        assert_eq!(MatrixRows::<Test>::get((999, epoch, 1)), Some(full_row));
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch),
            Some(round.clone())
        );
        System::set_block_number(round.reveal_block);
        for (&id, row) in &rows {
            let hotkey = Network::get_subnet_node_associated_hotkey(subnet, id).unwrap();
            assert_ok!(Network::reveal_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                id,
                row.clone(),
                [id as u8; 32]
            ));
        }
        assert_ok!(Network::set_subnet_node_limits(
            governance_origin(),
            5,
            256,
            8
        ));
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
            MatrixOutcome::Accepted
        );
    });
}

fn update_voting_parameters(subnet: u32, parameters: MatrixVotingParameters) -> DispatchResult {
    Network::owner_set_matrix_voting_parameters(
        RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
        subnet,
        parameters,
    )
}

#[test]
fn matrix_voting_authority_is_separate_from_algorithm_and_bounds() {
    new_test_ext().execute_with(|| {
        let (subnet, _) = fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        let parameters = MatrixVotingParameters::default();
        for origin in [
            RuntimeOrigin::root(),
            governance_origin(),
            RuntimeOrigin::none(),
        ] {
            assert_noop!(
                Network::owner_set_matrix_voting_parameters(origin, subnet, parameters),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        for (signer, id) in [(account(98765), subnet), (owner.clone(), u32::MAX)] {
            assert_noop!(
                Network::owner_set_matrix_voting_parameters(
                    RuntimeOrigin::signed(signer),
                    id,
                    parameters
                ),
                Error::<Test>::NotSubnetOwner
            );
        }
        for origin in [
            RuntimeOrigin::signed(owner.clone()),
            RuntimeOrigin::root(),
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(3, 5)),
        ] {
            assert_noop!(
                Network::set_matrix_voting_bounds(origin.clone(), MatrixVotingBounds::default()),
                sp_runtime::DispatchError::BadOrigin
            );
            assert_noop!(
                Network::set_matrix_config(origin, MatrixConfig::<Test>::get()),
                sp_runtime::DispatchError::BadOrigin
            );
        }
        SubnetsData::<Test>::mutate(subnet, |value| {
            value.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Attestation;
        });
        assert_noop!(
            update_voting_parameters(subnet, parameters),
            Error::<Test>::InvalidConsensusMechanism
        );
        SubnetsData::<Test>::mutate(subnet, |value| {
            value.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Matrix;
        });
        NetworkPaused::<Test>::put(true);
        assert_noop!(
            update_voting_parameters(subnet, parameters),
            Error::<Test>::Paused
        );
        // Collective limits remain administrable during a pause.
        assert_ok!(Network::set_matrix_voting_bounds(
            governance_origin(),
            MatrixVotingBounds::default()
        ));
        NetworkPaused::<Test>::put(false);
        assert_ok!(update_voting_parameters(subnet, parameters));
        SubnetOwner::<Test>::insert(subnet, account(98765));
        assert_noop!(
            Network::owner_set_matrix_voting_parameters(
                RuntimeOrigin::signed(owner),
                subnet,
                parameters
            ),
            Error::<Test>::NotSubnetOwner
        );
        assert_ok!(update_voting_parameters(subnet, parameters));
    });
}

#[test]
fn matrix_voting_limits_are_inclusive_and_validate_both_fields() {
    new_test_ext().execute_with(|| {
        let (subnet, _) = fixture();
        let mut bounds = MatrixVotingBounds::default();
        for parameters in [bounds.min, bounds.max] {
            assert_ok!(update_voting_parameters(subnet, parameters));
        }
        bounds.min = MatrixVotingParameters {
            validator_node_count_decay: Q / 4,
            validator_stake_weight_power: Q / 5,
        };
        bounds.max = MatrixVotingParameters {
            validator_node_count_decay: 3 * Q / 4,
            validator_stake_weight_power: 4 * Q / 5,
        };
        assert_ok!(Network::set_matrix_voting_bounds(
            governance_origin(),
            bounds
        ));
        System::assert_last_event(Event::<Test>::MatrixVotingBoundsUpdated { bounds }.into());
        for parameters in [bounds.min, bounds.max] {
            assert_ok!(update_voting_parameters(subnet, parameters));
            assert_eq!(
                SubnetMatrixVotingParameters::<Test>::get(subnet),
                parameters
            );
            System::assert_last_event(
                Event::<Test>::MatrixVotingParametersUpdated {
                    subnet_id: subnet,
                    owner: SubnetOwner::<Test>::get(subnet).unwrap(),
                    parameters,
                }
                .into(),
            );
        }
        macro_rules! check {
            ($field:ident) => {{
                for value in [
                    bounds.min.$field - 1,
                    bounds.max.$field + 1,
                    Q + 1,
                    u128::MAX,
                ] {
                    let parameters = MatrixVotingParameters {
                        $field: value,
                        ..bounds.min
                    };
                    assert_noop!(
                        update_voting_parameters(subnet, parameters),
                        if value > Q {
                            Error::<Test>::InvalidPercent
                        } else {
                            Error::<Test>::MatrixVotingParametersOutOfBounds
                        }
                    );
                }
                let mut invalid = bounds;
                invalid.min.$field = invalid.max.$field + 1;
                assert_noop!(
                    Network::set_matrix_voting_bounds(governance_origin(), invalid),
                    Error::<Test>::InvalidMatrixVotingBounds
                );
                for minimum in [false, true] {
                    let mut invalid = bounds;
                    if minimum {
                        invalid.min.$field = Q + 1;
                    } else {
                        invalid.max.$field = Q + 1;
                    }
                    assert_noop!(
                        Network::set_matrix_voting_bounds(governance_origin(), invalid),
                        Error::<Test>::InvalidMatrixVotingBounds
                    );
                }
            }};
        }
        check!(validator_node_count_decay);
        check!(validator_stake_weight_power);
        let fixed = MatrixVotingBounds {
            min: bounds.min,
            max: bounds.min,
        };
        assert_ok!(Network::set_matrix_voting_bounds(
            governance_origin(),
            fixed
        ));
        assert_ok!(update_voting_parameters(subnet, bounds.min));
        assert_noop!(
            update_voting_parameters(subnet, bounds.max),
            Error::<Test>::MatrixVotingParametersOutOfBounds
        );
        // Compiled defaults for untouched subnets obey new bounds too.
        assert_eq!(Network::matrix_voting_parameters(9999), Some(bounds.min));
    });
}

#[test]
fn matrix_owner_voting_is_per_subnet_and_removed_with_the_subnet() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let other = subnet + 1;
        SubnetsData::<Test>::insert(
            other,
            SubnetData {
                id: other,
                consensus_mechanism: ConsensusMechanism::Matrix,
                ..Default::default()
            },
        );
        SubnetOwner::<Test>::insert(other, account(98765));
        let parameters = MatrixVotingParameters {
            validator_node_count_decay: Q / 2,
            validator_stake_weight_power: 0,
        };
        assert_ok!(update_voting_parameters(subnet, parameters));
        assert_eq!(
            Network::matrix_voting_parameters(other),
            Some(MatrixVotingParameters::default())
        );
        assert_eq!(MatrixConfig::<Test>::get(), old_round.parameters);
        // Replacements are immediate, with no Attestation update cooldown.
        assert_ok!(update_voting_parameters(
            subnet,
            MatrixVotingParameters::default()
        ));
        assert_ok!(update_voting_parameters(subnet, parameters));
        assert_eq!(Network::matrix_voting_parameters(subnet), Some(parameters));
        assert!(!ConsensusValidatorNodeCountDecay::<Test>::contains_key(
            subnet
        ));
        assert!(!ConsensusValidatorStakeWeightPower::<Test>::contains_key(
            subnet
        ));
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(old_round));
        Network::open_matrix_round(subnet, epoch + 1);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap().voting,
            parameters
        );
        assert_ok!(update_voting_parameters(other, parameters));
        Network::do_remove_subnet(subnet, SubnetRemovalReason::Owner);
        Network::cleanup_removed_subnets(&mut WeightMeter::new());
        assert!(!SubnetMatrixVotingParameters::<Test>::contains_key(subnet));
        assert_eq!(SubnetMatrixVotingParameters::<Test>::get(other), parameters);
    });
}

#[test]
fn tightened_matrix_voting_limits_preserve_open_rounds_and_constrain_future_weights() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let requested = MatrixVotingParameters {
            validator_node_count_decay: 0,
            validator_stake_weight_power: Q,
        };
        assert_ok!(update_voting_parameters(subnet, requested));
        let bounds = MatrixVotingBounds {
            min: MatrixVotingParameters {
                validator_node_count_decay: Q / 4,
                validator_stake_weight_power: Q / 4,
            },
            max: MatrixVotingParameters {
                validator_node_count_decay: Q / 2,
                validator_stake_weight_power: Q / 2,
            },
        };
        assert_ok!(Network::set_matrix_voting_bounds(
            governance_origin(),
            bounds
        ));
        let effective = MatrixVotingParameters {
            validator_node_count_decay: Q / 4,
            validator_stake_weight_power: Q / 2,
        };
        assert_eq!(Network::matrix_voting_parameters(subnet), Some(effective));
        let info = Network::rpc_get_subnet_info(subnet).unwrap();
        assert_eq!(
            info.consensus_validator_node_count_decay.0,
            effective.validator_node_count_decay
        );
        assert_eq!(
            info.consensus_validator_stake_weight_power.0,
            effective.validator_stake_weight_power
        );
        assert_noop!(
            update_voting_parameters(subnet, requested),
            Error::<Test>::MatrixVotingParametersOutOfBounds
        );
        Network::open_matrix_round(subnet, epoch);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch),
            Some(old_round.clone())
        );
        // Settlement uses the original frozen stake despite changed owner requests and bounds.
        let rows = uniform(&old_round);
        let expected = math::calculate(&old_round, &rows);
        submit_rows(subnet, epoch, &rows);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(MatrixResults::<Test>::get(subnet, epoch), Some(expected));
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert_eq!(next.voting, effective);
        assert_eq!(next.parameters, old_round.parameters);
        assert_eq!(
            next.stake,
            Network::snapshot_consensus_voting_weights(
                subnet,
                &effective,
                &next
                    .nodes
                    .iter()
                    .map(|node| (node.id, node.validator_id))
                    .collect()
            )
        );
        assert_eq!(SubnetMatrixVotingParameters::<Test>::get(subnet), requested);
    });
}

#[test]
fn malformed_matrix_voting_storage_prevents_new_rounds() {
    for corrupt_bounds in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            let old_round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            if corrupt_bounds {
                MatrixVotingLimits::<Test>::mutate(|bounds| {
                    bounds.min.validator_node_count_decay = Q + 1
                });
            } else {
                SubnetMatrixVotingParameters::<Test>::mutate(subnet, |voting| {
                    voting.validator_stake_weight_power = Q + 1
                });
            }
            assert_eq!(Network::matrix_voting_parameters(subnet), None);
            Network::open_matrix_round(subnet, epoch + 1);
            assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch + 1));
            assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(old_round));
        });
    }
}

use super::{mock::*, test_utils::*};
use crate::{consensus::matrix::math, *};
use codec::Encode;
use frame_support::{
    assert_noop, assert_ok,
    traits::{Currency, Get, Hooks},
    weights::Weight,
};

const Q: u128 = PERCENTAGE_FACTOR_U128;

fn cutoffs(gain: u128, loss: u128) -> math::ReputationThresholds {
    math::ReputationThresholds { gain, loss }
}

#[test]
fn commitment_matches_independently_encoded_scale_test_vector() {
    // Independently encoded with little-endian integers, SCALE vector lengths,
    // fixed-size tag/salt, and Python hashlib.blake2b(digest_size=32).
    let round = pure_round(3);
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
        "fee5e7c5835d70e94b468107b8f1bade5dda6ba3d6f85f2ff94406105b7f443c"
    );
}

fn pure_round(count: u32) -> MatrixRound {
    MatrixRound {
        reputation: MatrixReputation::default(),
        start_block: 0,
        reveal_block: 5,
        end_block: 10,
        nodes: (1..=count)
            .map(|id| SubnetNode {
                id,
                validator_id: id,
                classification: SubnetNodeClassification {
                    node_class: SubnetNodeClass::Active,
                    start_epoch: 0,
                },
            })
            .collect(),
        identities: (1..=count).map(|id| (id, id)).collect(),
        stake: ConsensusAttestorWeightSnapshot {
            weights: (1..=count).map(|id| (id, 1)).collect(),
            total_weight: count as u128,
        },
        policy: ConsensusPolicySnapshot::default(),
        parameters: MatrixParameters {
            accuracy_weight: Q / 2,
            ..DefaultMatrixConfig::<Test>::get()
        },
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
    math::normalize(
        &entries
            .iter()
            .map(|(id, value)| (*id, U256::from(*value)))
            .collect(),
    )
    .into_iter()
    .map(|(subnet_node_id, score)| SubnetNodeConsensusData {
        subnet_node_id,
        score,
    })
    .collect::<Vec<_>>()
    .try_into()
    .unwrap()
}

fn uniform(round: &MatrixRound) -> BTreeMap<u32, MatrixScores<Test>> {
    round
        .identities
        .keys()
        .map(|&id| {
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
    increase_epochs(50);
    let name = b"matrix-fixture".to_vec();
    let mut data = default_registration_subnet_data(
        get_subnet_id_key_offset(TotalSubnetUids::<Test>::get() + 1),
        MaxAttestationSubnetNodes::<Test>::get(),
        name.clone(),
        0,
        4,
    );
    data.consensus_mechanism = ConsensusMechanism::Matrix;
    build_registered_subnet(name.clone(), 0, 4, 10_000 * Q, 100 * Q, true, Some(data));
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
    for node in 1..=4 {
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
    FinalSubnetEmissionWeights::<Test>::insert(
        epoch + 1,
        DistributionData {
            subnets_emissions: 10 * Q,
            subnet_weights: BTreeMap::from([(subnet, Q)]),
        },
    );
    (subnet, epoch)
}

fn raw_row(round: &MatrixRound, node: u32, score: u128) -> MatrixScores<Test> {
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

fn submit_rows(subnet: u32, epoch: u32, rows: &BTreeMap<u32, MatrixScores<Test>>) {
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
        (1, scores(&[(3, Q)])),
        (2, scores(&[(3, Q)])),
        (3, scores(&[(1, Q), (4, Q)])),
    ]);
    let result = math::calculate(&round, &rows);
    assert_eq!(result.nodes[&3].performance, Q);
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
        scores(&[(1, Q)]),     // Self.
        scores(&[(99, Q)]),    // Outside the roster.
        scores(&[(2, Q + 1)]), // Above the absolute scale.
        scores(&[(2, u128::MAX)]),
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
    round.identities.insert(2, 1);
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
    // All performance is assigned to a Probation target, so the accuracy contribution survives.
    let mut probation = pure_round(4);
    probation.nodes[3].classification.node_class = SubnetNodeClass::Probation;
    probation.identities.remove(&4);
    probation.stake.weights.remove(&4);
    probation.stake.total_weight = 3;
    let rows = (1..=3)
        .map(|id| {
            (
                id,
                normalized(
                    &probation
                        .nodes
                        .iter()
                        .filter(|n| n.id != id)
                        .map(|n| (n.id, u128::from(n.id == 4)))
                        .collect::<Vec<_>>(),
                ),
            )
        })
        .collect();
    let result = math::calculate(&probation, &rows);
    assert_eq!(result.nodes[&4].weight, 0);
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
        round.identities.insert(node.id, 1);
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
        round.identities.insert(node.id, 1);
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
fn matrix_snapshot_reuses_attestation_weight_calculation() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(
            round.stake,
            Network::snapshot_consensus_attestor_weights(subnet, &round.policy, &round.identities)
        );
        let validator = round.identities[&1];
        ValidatorDelegateStakeBalance::<Test>::insert(validator, u128::MAX);
        ValidatorNodeDelegateStakeWeights::<Test>::mutate(validator, |weights| {
            weights.insert((subnet, 1), Q / 7);
        });
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), round);
        let mut policy = round.policy;
        for decay in [0, Q / 2, Q] {
            for power in [Q / 2, Q] {
                policy.consensus_validator_node_count_decay = decay;
                policy.consensus_validator_stake_weight_power = power;
                let parameters = MatrixParameters {
                    validator_node_count_decay: decay,
                    validator_stake_weight_power: power,
                    ..MatrixConfig::<Test>::get()
                };
                assert_ok!(Network::set_matrix_config(governance_origin(), parameters));
                Network::open_matrix_round(subnet, epoch + 1);
                let next = MatrixRounds::<Test>::take(subnet, epoch + 1).unwrap();
                assert_eq!(next.policy.consensus_validator_node_count_decay, decay);
                assert_eq!(next.policy.consensus_validator_stake_weight_power, power);
                assert_eq!(
                    next.stake,
                    Network::snapshot_consensus_attestor_weights(
                        subnet,
                        &next.policy,
                        &next.identities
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
        assert!(round.identities.values().all(|id| *id == validator));
        assert!(round.stake.weights.values().all(|weight| *weight > 0));
        assert_eq!(
            round.stake,
            Network::snapshot_consensus_attestor_weights(subnet, &round.policy, &round.identities)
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
            round.identities.retain(|id, _| *id <= 2);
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
            SubnetNodesData::<Test>::insert(other, node.id, node);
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
                policy.reputation_factors.non_attestor_decrease = Q / 10;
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
            policy.reputation_factors.non_attestor_decrease = Q / 10;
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
            // These Attestation participation settings do not constrain Matrix.
            round.policy.super_majority_attestation_ratio = Q;
            round.policy.reputation_factors.non_attestor_decrease = Q / 10;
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

#[test]
fn sixty_four_node_matrix_is_bounded_and_slot_reservation_fits() {
    new_test_ext().execute_with(|| {
        let round = pure_round(64);
        let result = math::calculate(&round, &uniform(&round));
        assert_eq!(result.nodes.len(), 64);
        assert_eq!(result.nodes.values().map(|n| n.weight).sum::<u128>(), Q);
        assert!(Network::matrix_slot_weight().all_lte(MaximumHooksWeight::get()));
        let (subnet, _) = fixture();
        assert_eq!(Network::subnet_node_capacity(subnet), 64);
        TotalAdmittedSubnetNodes::<Test>::insert(subnet, 64);
        assert_noop!(
            Network::perform_admit_subnet_node(
                subnet,
                SubnetState::Active,
                SubnetNode {
                    id: 65,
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
fn probation_is_scored_promoted_and_never_paid_for_its_probation_round() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::remove(subnet, epoch);
        assert_ok!(Network::remove_node_from_election_slot(subnet, 4));
        SubnetNodesData::<Test>::mutate(subnet, 4, |node| {
            node.classification.node_class = SubnetNodeClass::Probation
        });
        Network::open_matrix_round(subnet, epoch);
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert!(round.nodes.iter().any(|n| n.id == 4));
        assert!(!round.identities.contains_key(&4));
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet, 4).unwrap();
        assert_noop!(
            Network::commit_matrix_scores(
                RuntimeOrigin::signed(hotkey),
                subnet,
                epoch,
                4,
                Default::default()
            ),
            Error::<Test>::InvalidValidatorId
        );
        SubnetNodeProbationProgress::<Test>::insert(
            subnet,
            4,
            round.policy.probation_rounds.saturating_sub(1),
        );
        let before = NodeSubnetStake::<Test>::get(4, subnet);
        submit(subnet, epoch, &[1]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(NodeSubnetStake::<Test>::get(4, subnet), before);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch).unwrap().nodes[&4].weight,
            0
        );
        assert_eq!(
            SubnetNodesData::<Test>::get(subnet, 4)
                .classification
                .node_class,
            SubnetNodeClass::Active
        );
    });
}

#[test]
fn matrix_workers_ignore_attestation_nonparticipation_reputation_factors() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        // Matrix ignores the Attestation supermajority policy even when set to unanimity.
        MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
            let policy = &mut round.as_mut().unwrap().policy;
            policy.super_majority_attestation_ratio = Q;
            policy.reputation_factors.non_attestor_decrease = Q / 10;
        });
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
            ConsensusHistoryCleanupQueue::<Test>::get(subnet),
            Some(ConsensusHistoryCleanupStage::Matrix)
        );
        Network::cleanup_removed_subnet_consensus_history(&mut WeightMeter::new());
        assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch));
    });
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
        round.identities.insert(node.id, 1);
    }
    assert_eq!(math::reputation_thresholds(&round, &result), expected);
    round.nodes[2].classification.node_class = SubnetNodeClass::Probation;
    assert_eq!(
        math::reputation_thresholds(&round, &result),
        BTreeMap::from([
            (1, cutoffs(9 * Q / 10, 7 * Q / 10)),
            (2, cutoffs(9 * Q / 10, 0)),
        ])
    );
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
            round.identities.remove(&4);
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
                round.identities.remove(&4);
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
            let (subnet, epoch) = fixture();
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
                policy.super_majority_attestation_ratio = Q;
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
            let (subnet, epoch) = fixture();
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
        let (subnet, epoch) = fixture();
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
        assert_eq!(
            SubnetMatrixReputation::<Test>::get(subnet)
                .pending
                .unwrap()
                .reputation,
            updated
        );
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
        assert_eq!(
            SubnetMatrixReputation::<Test>::get(subnet)
                .pending
                .unwrap()
                .reputation,
            initial
        );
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
fn probation_keeps_performance_recovery_without_a_score_row() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        MatrixRounds::<Test>::remove(subnet, epoch);
        assert_ok!(Network::remove_node_from_election_slot(subnet, 4));
        SubnetNodesData::<Test>::mutate(subnet, 4, |node| {
            node.classification.node_class = SubnetNodeClass::Probation;
        });
        Network::open_matrix_round(subnet, epoch);
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        let previous = 80 * Q / 100;
        SubnetNodeReputation::<Test>::insert(subnet, 4, previous);
        submit(subnet, epoch, &[1, 2, 3]);
        Network::settle_matrix_round(subnet, epoch + 1);
        let result = MatrixResults::<Test>::get(subnet, epoch).unwrap();
        assert!(!result.nodes[&4].has_accuracy_reference);
        assert!(result.nodes[&4].performance > 0);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 4),
            Some(Network::increase_rep(
                previous,
                round.policy.reputation_factors.included_increase,
                None
            ))
        );
    });
}

#[test]
fn probation_without_weighted_assessments_keeps_reputation_and_progress() {
    for zero_stake_reveals in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::remove(subnet, epoch);
            assert_ok!(Network::remove_node_from_election_slot(subnet, 4));
            SubnetNodesData::<Test>::mutate(subnet, 4, |node| {
                node.classification.node_class = SubnetNodeClass::Probation;
            });
            Network::open_matrix_round(subnet, epoch);
            SubnetNodeReputation::<Test>::insert(subnet, 4, 80 * Q / 100);
            SubnetNodeProbationProgress::<Test>::insert(subnet, 4, 1);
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
            assert_eq!(SubnetNodeProbationProgress::<Test>::get(subnet, 4), 1);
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
                policy.super_majority_attestation_ratio = Q;
                policy.min_weight_decrease_reputation_threshold = 0;
                policy.reputation_factors.non_attestor_decrease = Q / 10;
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
        invalid!(validator_node_count_decay, Q + 1);
        invalid!(validator_stake_weight_power, Q + 1);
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

#[test]
fn configured_performance_threshold_and_promotion_reputation_are_snapshotted() {
    for received in [Q / 2, Q / 2 + 1] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = fixture();
            MatrixRounds::<Test>::remove(subnet, epoch);
            assert_ok!(Network::remove_node_from_election_slot(subnet, 4));
            SubnetNodesData::<Test>::mutate(subnet, 4, |node| {
                node.classification.node_class = SubnetNodeClass::Probation;
            });
            let parameters = MatrixReputation {
                performance_threshold: Q / 2,
                probation_promotion_reputation: 80 * Q / 100,
                ..MatrixReputation::default()
            };
            assert_ok!(update_reputation_config(subnet, parameters));
            let epoch = epoch + 1;
            set_block_to_subnet_slot_epoch(epoch, subnet);
            SubnetNodeReputation::<Test>::insert(subnet, 4, 80 * Q / 100);
            SubnetNodeProbationProgress::<Test>::insert(
                subnet,
                4,
                ProbationRounds::<Test>::get(subnet) - 1,
            );
            Network::open_matrix_round(subnet, epoch);
            let frozen = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            // Later configuration must not alter either threshold for this round.
            assert_ok!(update_reputation_config(
                subnet,
                MatrixReputation::default()
            ));
            submit_rows(
                subnet,
                epoch,
                &BTreeMap::from([(1, scores(&[(4, received)]))]),
            );
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(MatrixRounds::<Test>::get(subnet, epoch).unwrap(), frozen);
            let promoted = received > parameters.performance_threshold;
            assert_eq!(
                SubnetNodesData::<Test>::get(subnet, 4)
                    .classification
                    .node_class,
                if promoted {
                    SubnetNodeClass::Active
                } else {
                    SubnetNodeClass::Probation
                }
            );
            if promoted {
                assert!(SubnetNodeReputation::<Test>::get(subnet, 4).unwrap() < Q);
            } else {
                assert!(SubnetNodeReputation::<Test>::get(subnet, 4).unwrap() < 80 * Q / 100);
                assert_eq!(SubnetNodeProbationProgress::<Test>::get(subnet, 4), 0);
            }
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().nodes[&4].weight,
                0
            );
        });
    }
}

fn full_reputation_bounds() -> MatrixReputationBounds {
    MatrixReputationBounds {
        min: MatrixReputation {
            reputation_gain_min_accuracy: 1,
            reputation_gain_peer_factor: 0,
            reputation_accuracy_tolerance: 0,
            max_reputation_decrease: 0,
            max_reputation_increase: 0,
            performance_threshold: 0,
            probation_promotion_reputation: 0,
        },
        max: MatrixReputation {
            reputation_gain_min_accuracy: Q - 1,
            reputation_gain_peer_factor: Q - 1,
            reputation_accuracy_tolerance: Q,
            max_reputation_decrease: Q,
            max_reputation_increase: Q,
            performance_threshold: Q - 1,
            probation_promotion_reputation: Q,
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
        check!(performance_threshold);
        check!(probation_promotion_reputation);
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
        inverted!(performance_threshold);
        inverted!(probation_promotion_reputation);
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
        assert_eq!(
            Network::matrix_reputation_for_epoch(9999, 0),
            Some(initial.min)
        );
        System::assert_last_event(
            Event::<Test>::MatrixReputationBoundsUpdated { bounds: fixed }.into(),
        );
    });
}

#[test]
fn tightened_collective_bounds_apply_to_pending_and_current_policy_but_not_open_rounds() {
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
            Network::matrix_reputation_for_epoch(subnet, epoch)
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
        assert_eq!(
            SubnetMatrixReputation::<Test>::get(subnet)
                .pending
                .unwrap()
                .reputation,
            requested
        );
    });
}

#[test]
fn owner_reputation_cooldown_is_per_subnet_and_configuration_is_removed_with_subnet() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = fixture();
        let initial = MatrixReputation::default();
        let updated = MatrixReputation {
            reputation_accuracy_tolerance: Q / 5,
            ..initial
        };
        SubnetOwnerFactorCooldownEpochs::<Test>::put(3);
        assert_ok!(update_reputation_config(subnet, updated));
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        System::assert_last_event(
            Event::<Test>::MatrixReputationUpdateScheduled {
                subnet_id: subnet,
                owner: owner.clone(),
                reputation: updated,
                effective_subnet_epoch: epoch + 3,
            }
            .into(),
        );
        assert_eq!(
            Network::matrix_reputation_for_epoch(subnet, epoch + 2),
            Some(initial)
        );
        assert_eq!(
            Network::matrix_reputation_for_epoch(subnet, epoch + 3),
            Some(updated)
        );
        assert_eq!(
            Network::matrix_reputation_for_epoch(subnet + 1, epoch + 3),
            Some(initial)
        );
        // A replacement restarts the delay and cannot pull a future change forward.
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        let replacement = MatrixReputation {
            reputation_accuracy_tolerance: 15 * Q / 100,
            ..initial
        };
        assert_ok!(update_reputation_config(subnet, replacement));
        assert_eq!(
            Network::matrix_reputation_for_epoch(subnet, epoch + 3),
            Some(initial)
        );
        assert_eq!(
            Network::matrix_reputation_for_epoch(subnet, epoch + 4),
            Some(replacement)
        );
        // Canonical ownership, rather than validator identity, controls the setter.
        SubnetOwner::<Test>::insert(subnet, account(98765));
        assert_noop!(
            Network::owner_set_matrix_reputation(RuntimeOrigin::signed(owner), subnet, initial),
            Error::<Test>::NotSubnetOwner
        );
        SubnetOwnerFactorCooldownEpochs::<Test>::put(0);
        assert_ok!(update_reputation_config(subnet, updated));
        assert_eq!(
            SubnetMatrixReputation::<Test>::get(subnet)
                .pending
                .unwrap()
                .effective_subnet_epoch,
            epoch + 2
        );
        Network::do_remove_subnet(subnet, SubnetRemovalReason::Owner);
        assert!(!SubnetMatrixReputation::<Test>::contains_key(subnet));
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
        MatrixReputation {
            performance_threshold: Q,
            ..MatrixReputation::default()
        },
        MatrixReputation {
            probation_promotion_reputation: Q + 1,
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
        let full_row = raw_row(&pure_round(64), 1, Q / 2);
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

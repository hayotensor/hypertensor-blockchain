use super::{matrix, mock::*, test_utils::*};
use crate::*;
use frame_support::{
    assert_noop, assert_ok,
    traits::{Currency, Hooks},
};

const Q: u128 = PERCENTAGE_FACTOR_U128;

fn register_with(
    subnet: u32,
    validator: u32,
    stake: u128,
    max_burn: u128,
    direct: bool,
) -> DispatchResult {
    let origin = RuntimeOrigin::signed(ValidatorColdkey::<Test>::get(validator).unwrap());
    if direct {
        Network::do_register_subnet_node(
            origin, validator, subnet, None, None, None, None, stake, None, None, max_burn,
        )
    } else {
        Network::register_subnet_node(
            origin, validator, subnet, None, None, None, None, stake, None, None, max_burn,
        )
    }
}

fn register(subnet: u32, validator: u32) -> DispatchResult {
    register_with(
        subnet,
        validator,
        SubnetMinStakeBalance::<Test>::get(subnet),
        u128::MAX,
        false,
    )
}

fn fund(validator: u32) {
    drop(Balances::deposit_creating(
        &ValidatorColdkey::<Test>::get(validator).unwrap(),
        100_000 * Q,
    ));
}

// Leave the current round unopened so tests can set up the policy/membership it will freeze.
fn full_subnet(age: u32, immunity: u32) -> (u32, u32) {
    let (subnet, first) = matrix::fixture();
    fund(1);
    MaxMatrixSubnetNodes::<Test>::put(4);
    assert_ok!(Network::owner_set_matrix_node_immunity_epochs(
        RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
        subnet,
        immunity
    ));
    let epoch = first + age;
    if age > 0 {
        set_block_to_subnet_slot_epoch(epoch - 1, subnet);
        Network::open_matrix_round(subnet, epoch - 1);
        set_block_to_subnet_slot_epoch(epoch, subnet);
        Network::settle_matrix_round(subnet, epoch);
        assert_eq!(
            MatrixResults::<Test>::get(subnet, epoch - 1)
                .unwrap()
                .outcome,
            MatrixOutcome::NoScores
        );
    }
    (subnet, epoch)
}

// Isolate selection from Matrix arithmetic; the end-to-end test below produces real weights.
fn set_weights(subnet: u32, epoch: u32, weights: &[(u32, u128)]) {
    MatrixResults::<Test>::insert(
        subnet,
        epoch,
        MatrixResult {
            outcome: MatrixOutcome::Accepted,
            revealed_weight: Q,
            revealed_nodes: weights.len() as u32,
            nodes: weights
                .iter()
                .map(|&(id, weight)| {
                    (
                        id,
                        MatrixNodeResult {
                            weight,
                            ..Default::default()
                        },
                    )
                })
                .collect(),
        },
    );
}

#[test]
fn matrix_full_registration_uses_settled_weights_and_preserves_the_open_round() {
    new_test_ext().execute_with(|| {
        let (subnet, first) = matrix::fixture();
        fund(1);
        MaxMatrixSubnetNodes::<Test>::put(4);
        // Use actual commit/reveal and slot settlement. Target 3 performs worst.
        MatrixConfig::<Test>::mutate(|parameters| parameters.accuracy_weight = 0);
        let previous = first + 9;
        set_block_to_subnet_slot_epoch(previous, subnet);
        Network::open_matrix_round(subnet, previous);
        let rows = (1..=4)
            .map(|scorer| {
                let scores: MatrixScores<Test> = (1..=4)
                    .filter(|id| *id != scorer)
                    .map(|id| SubnetNodeConsensusData {
                        subnet_node_id: id,
                        score: if id == 3 { Q / 10 } else { Q / 2 },
                    })
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
                (scorer, scores)
            })
            .collect();
        matrix::submit_rows(subnet, previous, &rows);
        let epoch = previous + 1;
        set_block_to_subnet_slot_epoch(epoch, subnet);
        Network::on_initialize(System::block_number());
        let result = MatrixResults::<Test>::get(subnet, previous).unwrap();
        assert_eq!(result.outcome, MatrixOutcome::Accepted);
        assert_eq!(
            result
                .nodes
                .iter()
                .min_by_key(|(id, node)| (node.weight, **id))
                .map(|(id, _)| *id),
            Some(3)
        );
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert!(round.immune_nodes.is_empty());
        let old_stake = NodeSubnetStake::<Test>::get(3, subnet);
        let old_owner = SubnetNodeValidatorId::<Test>::get(subnet, 3).unwrap();
        let totals = (TotalNodes::<Test>::get(), TotalAdmittedNodes::<Test>::get());
        assert_ok!(register(subnet, 1));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 3));
        assert!(!SubnetNodeReputation::<Test>::contains_key(subnet, 3));
        assert_eq!(NodeSubnetStake::<Test>::get(3, subnet), old_stake);
        assert_eq!(
            SubnetNodeValidatorId::<Test>::get(subnet, 3),
            Some(old_owner)
        );
        assert!(!ValidatorSubnetNodes::<Test>::get(old_owner)
            .get(&subnet)
            .is_some_and(|nodes| nodes.contains(&3)));
        assert!(
            !ValidatorNodeDelegateStakeWeights::<Test>::get(old_owner).contains_key(&(subnet, 3))
        );
        assert_eq!(TotalSubnetNodes::<Test>::get(subnet), 4);
        assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 4);
        assert_eq!(
            (TotalNodes::<Test>::get(), TotalAdmittedNodes::<Test>::get()),
            totals
        );
        assert_eq!(TotalSubnetNodeUids::<Test>::get(subnet), 5);
        assert_eq!(
            SubnetNodesData::<Test>::get(subnet, 5)
                .classification
                .start_epoch,
            epoch + 1
        );
        assert!(SubnetNodeQueue::<Test>::get(subnet).is_empty());
        assert_eq!(
            QueuedSubnetNodesData::<Test>::iter_prefix(subnet).count(),
            0
        );
        assert!(SubnetNodeElectionSlots::<Test>::get(subnet).is_empty());
        assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(round));
        assert_eq!(MatrixResults::<Test>::get(subnet, previous), Some(result));
        let events = network_events();
        let removed = events
            .iter()
            .position(|event| {
                *event
                    == Event::SubnetNodeRemoved {
                        subnet_id: subnet,
                        subnet_node_id: 3,
                    }
            })
            .unwrap();
        let admitted = events
            .iter()
            .position(|event| {
                *event
                    == Event::SubnetNodeAdmitted {
                        subnet_id: subnet,
                        subnet_node_id: 5,
                    }
            })
            .unwrap();
        assert!(removed < admitted);
        set_block_to_subnet_slot_epoch(epoch + 1, subnet);
        Network::open_matrix_round(subnet, epoch + 1);
        let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
        assert!(next.node(3).is_none());
        assert!(next.node(5).is_some());
        assert!(next.immune_nodes.contains(&5));
    });
}

#[test]
fn matrix_replacement_breaks_weight_ties_by_lowest_node_id_and_skips_removed_nodes() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = full_subnet(10, 10);
        set_weights(subnet, epoch - 1, &[(1, 10), (2, 1), (3, 1), (4, 20)]);
        Network::open_matrix_round(subnet, epoch);
        assert_ok!(register(subnet, 1));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 2));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 3));
        // Another registration in the same epoch skips departed 2 and protected newcomer 5.
        assert_ok!(register(subnet, 1));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 3));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 5));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 6));
        assert_eq!(TotalAdmittedSubnetNodes::<Test>::get(subnet), 4);
    });
}

#[test]
fn matrix_replacement_skips_a_lower_weight_immune_newcomer() {
    new_test_ext().execute_with(|| {
        let (subnet, first) = matrix::fixture();
        fund(1);
        MaxMatrixSubnetNodes::<Test>::put(5);
        assert_ok!(register(subnet, 1)); // 5 first participates at first + 1.
        let epoch = first + 10;
        set_block_to_subnet_slot_epoch(epoch - 1, subnet);
        Network::open_matrix_round(subnet, epoch - 1);
        set_block_to_subnet_slot_epoch(epoch, subnet);
        Network::settle_matrix_round(subnet, epoch);
        set_weights(
            subnet,
            epoch - 1,
            &[(1, 10), (2, 1), (3, 10), (4, 10), (5, 0)],
        );
        Network::open_matrix_round(subnet, epoch);
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch)
                .unwrap()
                .immune_nodes,
            BTreeSet::from([5])
        );
        assert_ok!(register(subnet, 1));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 5));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 2));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 6));
    });
}

#[test]
fn matrix_replacement_waits_for_the_exact_immunity_boundary_at_every_slot_offset() {
    for offset in [0, EpochLength::get() / 2, EpochLength::get() - 1] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = full_subnet(9, 10);
            Network::open_matrix_round(subnet, epoch);
            let slot = System::block_number();
            System::set_block_number(slot + offset);
            assert_noop!(
                register(subnet, 1),
                Error::<Test>::NoMatrixNodeEligibleForReplacement
            );
            set_block_to_subnet_slot_epoch(epoch + 1, subnet);
            Network::settle_matrix_round(subnet, epoch + 1);
            Network::open_matrix_round(subnet, epoch + 1);
            assert_ok!(register(subnet, 1)); // NoScores is a recorded all-zero tie.
            assert!(!SubnetNodesData::<Test>::contains_key(subnet, 1));
            assert!(SubnetNodesData::<Test>::contains_key(subnet, 5));
        });
    }
}

#[test]
fn matrix_replacement_uses_current_round_immunity_despite_owner_changes() {
    for (old, new) in [(10, 1), (1, 10)] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = full_subnet(2, old);
            Network::open_matrix_round(subnet, epoch);
            assert_ok!(Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(SubnetOwner::<Test>::get(subnet).unwrap()),
                subnet,
                new
            ));
            if old == 10 {
                assert_noop!(
                    register(subnet, 1),
                    Error::<Test>::NoMatrixNodeEligibleForReplacement
                );
            } else {
                assert_ok!(register(subnet, 1));
                assert!(!SubnetNodesData::<Test>::contains_key(subnet, 1));
            }
        });
    }
}

#[test]
fn matrix_replacement_never_falls_back_to_older_or_current_epoch_weights() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = full_subnet(10, 10);
        Network::open_matrix_round(subnet, epoch);
        set_weights(subnet, epoch - 2, &[(1, 0), (2, 10), (3, 10), (4, 10)]);
        set_weights(subnet, epoch, &[(1, 0), (2, 10), (3, 10), (4, 10)]);
        let previous = MatrixResults::<Test>::take(subnet, epoch - 1).unwrap();
        assert_noop!(
            register(subnet, 1),
            Error::<Test>::MatrixPreviousEpochWeightsUnavailable
        );
        MatrixResults::<Test>::insert(
            subnet,
            epoch - 1,
            MatrixResult {
                outcome: MatrixOutcome::Cancelled,
                ..previous
            },
        );
        assert_noop!(
            register(subnet, 1),
            Error::<Test>::MatrixPreviousEpochWeightsUnavailable
        );
        set_weights(subnet, epoch - 1, &[(1, 10), (2, 10), (3, 0), (4, 10)]);
        assert_ok!(register(subnet, 1));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 3));
    });
}

#[test]
fn registration_prunes_a_removed_subnet_without_reallocating_its_share() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = matrix::fixture();
        let frozen = MatrixRounds::<Test>::get(subnet, epoch).unwrap().stake;
        let stale = subnet + 1;
        fund(1);
        ValidatorSubnetNodes::<Test>::mutate(1, |nodes| {
            nodes.insert(stale, BTreeSet::from([1]));
        });
        TotalValidatorNodes::<Test>::insert(1, 2);
        ValidatorNodeDelegateStakeWeights::<Test>::insert(
            1,
            BTreeMap::from([((subnet, 1), Q / 4), ((stale, 1), 3 * Q / 4)]),
        );

        assert_ok!(register(subnet, 1));
        assert_eq!(
            ValidatorNodeDelegateStakeWeights::<Test>::get(1),
            BTreeMap::from([((subnet, 1), Q / 4), ((subnet, 5), 0)])
        );
        assert_eq!(TotalValidatorNodes::<Test>::get(1), 2);
        assert_eq!(
            ValidatorSubnetNodes::<Test>::get(1),
            BTreeMap::from([(subnet, BTreeSet::from([1, 5]))])
        );
        assert_eq!(
            MatrixRounds::<Test>::get(subnet, epoch).unwrap().stake,
            frozen
        );
    });
}

#[test]
fn matrix_replacement_updates_same_validator_ownership_allocations_and_counters() {
    for at_validator_cap in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = full_subnet(10, 10);
            Network::open_matrix_round(subnet, epoch);
            if at_validator_cap {
                // Size the existing bounded owner maps while leaving live selection unchanged.
                let cap = <Test as Config>::MaxValidatorNodesUpperBound::get();
                let ids: BTreeSet<_> = core::iter::once(1).chain(1000..1000 + cap - 1).collect();
                ValidatorSubnetNodes::<Test>::insert(1, BTreeMap::from([(subnet, ids.clone())]));
                ValidatorNodeDelegateStakeWeights::<Test>::insert(
                    1,
                    ids.into_iter()
                        .map(|id| ((subnet, id), if id == 1 { Q } else { 0 }))
                        .collect::<BTreeMap<_, _>>(),
                );
                TotalValidatorNodes::<Test>::insert(1, cap);
            }
            let before = TotalValidatorNodes::<Test>::get(1);
            assert_ok!(register(subnet, 1)); // All zero -> remove this validator's node 1.
            assert_eq!(TotalValidatorNodes::<Test>::get(1), before);
            let nodes = ValidatorSubnetNodes::<Test>::get(1);
            assert!(!nodes[&subnet].contains(&1));
            assert!(nodes[&subnet].contains(&5));
            assert_eq!(nodes[&subnet].len(), before as usize);
            let allocations = ValidatorNodeDelegateStakeWeights::<Test>::get(1);
            assert!(!allocations.contains_key(&(subnet, 1)));
            assert_eq!(
                allocations[&(subnet, 5)],
                if at_validator_cap { 0 } else { Q }
            );
            assert_eq!(allocations.len(), before as usize);
            if at_validator_cap {
                // Evicting the only positive allocation cannot give influence to other nodes.
                assert!(allocations.values().all(|&weight| weight == 0));
            }
        });
    }
}

#[test]
fn matrix_failed_registration_rolls_back_replacement_including_after_currency_withdrawal() {
    for direct in [false, true] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = full_subnet(10, 10);
            Network::open_matrix_round(subnet, epoch);
            let stake = SubnetMinStakeBalance::<Test>::get(subnet);
            assert_noop!(
                register_with(subnet, 1, 0, u128::MAX, direct),
                Error::<Test>::InvalidAmount
            );
            assert_noop!(
                register_with(subnet, 1, stake - 1, u128::MAX, direct),
                Error::<Test>::MinStakeNotReached
            );
            let burn = Network::calculate_burn_amount(subnet);
            if burn > 0 {
                assert_noop!(
                    register_with(subnet, 1, stake, burn - 1, direct),
                    Error::<Test>::MaxBurnAmountExceeded
                );
            }
            // increase_node_stake executes after funds, IDs and metadata have changed.
            TotalStake::<Test>::put(u128::MAX);
            assert_noop!(
                register_with(subnet, 1, stake, u128::MAX, direct),
                sp_runtime::ArithmeticError::Overflow
            );
        });
    }
}

#[test]
fn matrix_registration_above_a_lowered_cap_cannot_evict_multiple_nodes() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = full_subnet(10, 10);
        Network::open_matrix_round(subnet, epoch);
        MaxMatrixSubnetNodes::<Test>::put(3);
        assert_noop!(register(subnet, 1), Error::<Test>::MaxSubnetNodes);
    });
}

#[test]
fn matrix_replacement_without_an_open_round_still_obeys_immunity() {
    for age in [9, 10] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = full_subnet(age, 10);
            assert!(!MatrixRounds::<Test>::contains_key(subnet, epoch));
            if age == 9 {
                assert_noop!(
                    register(subnet, 1),
                    Error::<Test>::NoMatrixNodeEligibleForReplacement
                );
            } else {
                assert_ok!(register(subnet, 1));
            }
        });
    }
}

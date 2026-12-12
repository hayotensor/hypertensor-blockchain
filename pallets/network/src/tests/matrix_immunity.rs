use super::{matrix, mock::*, test_utils::*};
use crate::*;
use frame_support::{
    assert_noop, assert_ok,
    traits::{Currency, Hooks},
};

const Q: u128 = PERCENTAGE_FACTOR_U128;

#[test]
fn matrix_immunity_defaults_to_ten_and_owner_updates_obey_runtime_bounds() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = matrix::fixture();
        let owner = SubnetOwner::<Test>::get(subnet).unwrap();
        assert_eq!(SubnetMatrixNodeImmunityEpochs::<Test>::get(subnet), 10);
        assert_eq!(
            Network::get_subnet_info(subnet)
                .unwrap()
                .matrix_node_immunity_epochs,
            Some(10)
        );
        let original = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        assert_eq!(original.policy.node_immunity_epochs, 10);
        assert_eq!(
            original.immune_nodes,
            original.nodes.iter().map(|node| node.id).collect()
        );
        for invalid in [0, NetworkMaxMatrixNodeImmunityEpochs::get() + 1] {
            assert_noop!(
                Network::owner_set_matrix_node_immunity_epochs(
                    RuntimeOrigin::signed(owner.clone()),
                    subnet,
                    invalid
                ),
                Error::<Test>::InvalidMatrixNodeImmunityEpochs
            );
        }
        assert_noop!(
            Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(account(9999)),
                subnet,
                10
            ),
            Error::<Test>::NotSubnetOwner
        );
        assert_noop!(
            Network::owner_set_matrix_node_immunity_epochs(RuntimeOrigin::root(), subnet, 10),
            sp_runtime::DispatchError::BadOrigin
        );
        NetworkPaused::<Test>::put(true);
        assert_noop!(
            Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(owner.clone()),
                subnet,
                10
            ),
            Error::<Test>::Paused
        );
        NetworkPaused::<Test>::put(false);
        for value in [
            NetworkMinMatrixNodeImmunityEpochs::get(),
            NetworkMaxMatrixNodeImmunityEpochs::get(),
        ] {
            assert_ok!(Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(owner.clone()),
                subnet,
                value
            ));
            assert_eq!(SubnetMatrixNodeImmunityEpochs::<Test>::get(subnet), value);
            assert_eq!(
                Network::get_subnet_info(subnet)
                    .unwrap()
                    .matrix_node_immunity_epochs,
                Some(value)
            );
            assert!(
                network_events().contains(&Event::MatrixNodeImmunityEpochsUpdated {
                    subnet_id: subnet,
                    owner: owner.clone(),
                    value
                })
            );
            assert_eq!(
                MatrixRounds::<Test>::get(subnet, epoch),
                Some(original.clone())
            );
        }
        SubnetsData::<Test>::mutate(subnet, |s| {
            s.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Attestation
        });
        assert_noop!(
            Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(owner.clone()),
                subnet,
                10
            ),
            Error::<Test>::InvalidConsensusMechanism
        );
        assert_noop!(
            Network::do_owner_set_matrix_node_immunity_epochs(owner, subnet, 10),
            Error::<Test>::InvalidConsensusMechanism
        );
        assert_eq!(
            Network::get_subnet_info(subnet)
                .unwrap()
                .matrix_node_immunity_epochs,
            None
        );
        Network::do_remove_subnet(subnet, SubnetRemovalReason::Owner);
        Network::cleanup_removed_subnets(&mut frame_support::weights::WeightMeter::new());
        assert!(!SubnetMatrixNodeImmunityEpochs::<Test>::contains_key(
            subnet
        ));
    });
}

#[test]
fn matrix_bootstrap_immunity_covers_exactly_ten_eligible_rounds_then_removal_resumes() {
    new_test_ext().execute_with(|| {
        let (subnet, first_epoch) = matrix::fixture();
        // Registration time cannot consume a bootstrap node's immunity before consensus starts.
        assert!(
            SubnetNodesData::<Test>::get(subnet, 1)
                .classification
                .start_epoch
                < first_epoch
        );
        SubnetNodeReputation::<Test>::insert(subnet, 1, 1);
        for age in 0..=10 {
            let epoch = first_epoch + age;
            set_block_to_subnet_slot_epoch(epoch, subnet);
            Network::open_matrix_round(subnet, epoch);
            let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(round.immune_nodes.contains(&1), age < 10);
            // NoScores still checks automatic removal but does not alter reputation.
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::NoScores
            );
            assert_eq!(
                PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1),
                age == 10
            );
            assert_eq!(SubnetNodeReputation::<Test>::get(subnet, 1), Some(1));
            assert!(SubnetNodesData::<Test>::contains_key(subnet, 1));
        }
        set_block_to_subnet_slot_epoch(first_epoch + 11, subnet);
        Network::on_initialize(System::block_number());
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 1));
        assert!(!NodeElectionSlotIndex::<Test>::contains_key(subnet, 1));
        assert!(!PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1));
    });
}

#[test]
fn matrix_newcomer_immunity_uses_its_first_eligible_epoch_at_every_registration_offset() {
    for offset in [0, EpochLength::get() / 2, EpochLength::get() - 1] {
        new_test_ext().execute_with(|| {
            let (subnet, epoch) = matrix::fixture();
            let original = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            System::set_block_number(original.start_block + offset);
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
            assert!(!original.immune_nodes.contains(&node));
            for age in [0, 9, 10] {
                let next_epoch = epoch + 1 + age;
                set_block_to_subnet_slot_epoch(next_epoch, subnet);
                Network::open_matrix_round(subnet, next_epoch);
                let next = MatrixRounds::<Test>::get(subnet, next_epoch).unwrap();
                assert!(next.node(node).is_some());
                assert_eq!(next.immune_nodes.contains(&node), age < 10);
            }
            assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(original));
        });
    }
}

#[test]
fn matrix_immune_nodes_can_recover_below_minimum_reputation_and_earn_rewards() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = matrix::fixture();
        SubnetNodeReputation::<Test>::insert(subnet, 1, Q / 20);
        let before = NodeSubnetStake::<Test>::get(1, subnet);
        matrix::submit(subnet, epoch, &[1, 2, 3, 4]);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(525 * Q / 10_000)
        );
        assert!(NodeSubnetStake::<Test>::get(1, subnet) > before);
        assert!(!PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1));
        // Settlement remains idempotent during immunity.
        let paid = NodeSubnetStake::<Test>::get(1, subnet);
        Network::settle_matrix_round(subnet, epoch + 1);
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), paid);
    });
}

#[test]
fn matrix_immunity_preserves_service_penalties_and_protects_nodes_crossing_the_minimum() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = matrix::fixture();
        let round = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
        SubnetNodeReputation::<Test>::insert(subnet, 1, Q / 10);
        let rows: BTreeMap<_, MatrixScores<Test>> = round
            .nodes
            .iter()
            .map(|node| {
                let id = node.id;
                let scores: Vec<_> = round
                    .nodes
                    .iter()
                    .filter(|node| node.id != id)
                    .map(|node| SubnetNodeConsensusData {
                        subnet_node_id: node.id,
                        score: 0,
                    })
                    .collect();
                (id, scores.try_into().unwrap())
            })
            .collect();
        matrix::submit_rows(subnet, epoch, &rows);
        Network::settle_matrix_round(subnet, epoch + 1);
        // Accurate zero assessments gain 5%, then the service penalty removes 10%.
        assert_eq!(
            SubnetNodeReputation::<Test>::get(subnet, 1),
            Some(945 * Q / 10_000)
        );
        assert!(
            SubnetNodeReputation::<Test>::get(subnet, 1).unwrap()
                < round.policy.min_subnet_node_reputation
        );
        assert!(!PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1));
        assert!(SubnetNodesData::<Test>::contains_key(subnet, 1));
    });
}

#[test]
fn matrix_immunity_changes_cannot_rewrite_an_open_rounds_removal_decision() {
    for (old, new, age) in [(10, 1, 2), (1, 10, 2)] {
        new_test_ext().execute_with(|| {
            let (subnet, first_epoch) = matrix::fixture();
            let owner = SubnetOwner::<Test>::get(subnet).unwrap();
            assert_ok!(Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(owner.clone()),
                subnet,
                old
            ));
            let epoch = first_epoch + age;
            set_block_to_subnet_slot_epoch(epoch, subnet);
            Network::open_matrix_round(subnet, epoch);
            let original = MatrixRounds::<Test>::get(subnet, epoch).unwrap();
            assert_eq!(original.immune_nodes.contains(&1), age < old);
            assert_ok!(Network::owner_set_matrix_node_immunity_epochs(
                RuntimeOrigin::signed(owner),
                subnet,
                new
            ));
            assert_eq!(MatrixRounds::<Test>::get(subnet, epoch), Some(original));
            SubnetNodeReputation::<Test>::insert(subnet, 1, 1);
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                PendingAdmittedNodeRemovals::<Test>::get(subnet).contains(&1),
                age >= old
            );
            set_block_to_subnet_slot_epoch(epoch + 1, subnet);
            Network::open_matrix_round(subnet, epoch + 1);
            let next = MatrixRounds::<Test>::get(subnet, epoch + 1).unwrap();
            assert_eq!(next.policy.node_immunity_epochs, new);
            // Already quarantined nodes stay quarantined when an owner raises immunity.
            assert!(!next.immune_nodes.contains(&1));
        });
    }
}

#[test]
fn matrix_immunity_allows_voluntary_exit_and_collective_override() {
    new_test_ext().execute_with(|| {
        let (subnet, epoch) = matrix::fixture();
        assert!(MatrixRounds::<Test>::get(subnet, epoch)
            .unwrap()
            .immune_nodes
            .contains(&1));
        let owner_id = SubnetNodeValidatorId::<Test>::get(subnet, 1).unwrap();
        let coldkey = ValidatorColdkey::<Test>::get(owner_id).unwrap();
        let stake = NodeSubnetStake::<Test>::get(1, subnet);
        assert_ok!(Network::remove_subnet_node(
            RuntimeOrigin::signed(coldkey),
            subnet,
            1
        ));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 1));
        assert_eq!(NodeSubnetStake::<Test>::get(1, subnet), stake);
        assert_ok!(Network::collective_remove_subnet_node(
            RuntimeOrigin::from(pallet_collective::RawOrigin::Members(4, 5)),
            subnet,
            2
        ));
        assert!(!SubnetNodesData::<Test>::contains_key(subnet, 2));
    });
}

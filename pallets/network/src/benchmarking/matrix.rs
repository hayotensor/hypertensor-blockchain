//! Matrix submission and capacity fixtures. All setup is outside measured execution.
//! Production submissions use the actual ceiling; capacity research can lift it in isolation.
use super::*;
use sp_runtime::traits::Hash;

pub(super) struct Fixture {
    pub subnet: u32,
    pub epoch: u32,
    pub nodes: u32,
}

pub(super) fn raw_scores<T: Config>(nodes: u32, scorer: u32) -> MatrixScores<T> {
    (1..=nodes)
        .filter(|id| *id != scorer)
        .map(|id| SubnetNodeConsensusData {
            subnet_node_id: id,
            // Dense scores spanning the supported u128 range.
            score: u128::from_le_bytes(blake2_128(&(scorer, id).encode())),
        })
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

// The other physical subnets can be full. Distribute their memberships over this
// round's identities, respecting the per-validator cap. Unlike filling every map
// to 512 independently, this is reachable within the network's total node bound.
fn load_allocation_maps<T: Config>(subnet: u32, nodes: u32) {
    let per_subnet = T::MaxSubnetNodesUpperBound::get();
    let external = T::MaxPhysicalSubnetsUpperBound::get()
        .saturating_sub(1)
        .saturating_mul(per_subnet)
        .min(nodes.saturating_mul(T::MaxValidatorNodesUpperBound::get().saturating_sub(1)));
    for id in 1..=nodes {
        let validator = SubnetNodeValidatorId::<T>::get(subnet, id).unwrap();
        let mut owned = ValidatorSubnetNodes::<T>::get(validator);
        let mut keys = vec![(subnet, id)];
        for index in (id - 1..external).step_by(nodes as usize) {
            let other_subnet = subnet + 1 + index / per_subnet;
            let other_node = 1 + index % per_subnet;
            owned.entry(other_subnet).or_default().insert(other_node);
            keys.push((other_subnet, other_node));
        }
        let count = keys.len() as u128;
        let base = PERCENTAGE_FACTOR_U128 / count;
        let mut weights: BTreeMap<_, _> = keys.into_iter().map(|key| (key, base)).collect();
        *weights.get_mut(&(subnet, id)).unwrap() += PERCENTAGE_FACTOR_U128 % count;
        ValidatorSubnetNodes::<T>::insert(validator, owned);
        ValidatorNodeDelegateStakeWeights::<T>::insert(validator, weights);
        TotalValidatorNodes::<T>::insert(validator, count as u32);
    }
}

pub(super) fn fixture<T: Config>(nodes: u32, rows: bool) -> Fixture {
    assert!(
        nodes <= T::MaxMatrixSubnetNodesUpperBound::get()
            && nodes <= T::MaxSubnetNodesUpperBound::get()
    );
    MaxMatrixSubnetNodes::<T>::put(nodes);
    let subnet = capacity::promotion_elected_fixture::<T>(nodes, false);
    // Reuse the shared funded fixture; mechanism selection itself is outside timing.
    for node in SubnetNodeElectionSlots::<T>::get(subnet) {
        assert!(Network::<T>::remove_node_from_election_slot(subnet, node).unwrap());
    }
    SubnetNodeElectionSlots::<T>::remove(subnet);
    TotalSubnetElectableNodes::<T>::remove(subnet);
    SubnetsData::<T>::mutate(subnet, |data| {
        data.as_mut().unwrap().consensus_mechanism = ConsensusMechanism::Matrix;
    });
    load_allocation_maps::<T>(subnet, nodes);
    assert!(nodes >= 3);
    let epoch = Network::<T>::get_current_subnet_epoch_as_u32(subnet);
    // Include the largest immunity snapshot in submission and capacity measurements.
    for node in 1..=nodes {
        SubnetNodesData::<T>::mutate(subnet, node, |data| data.classification.start_epoch = epoch);
    }
    Network::<T>::open_matrix_round(subnet, epoch);
    let round = MatrixRounds::<T>::get(subnet, epoch).expect("Matrix round opens");
    assert_eq!(round.nodes.len(), nodes as usize);
    assert_eq!(round.immune_nodes.len(), nodes as usize);
    assert_eq!(round.roster_hash, T::Hashing::hash_of(&round.nodes));
    assert!(SubnetNodeQueue::<T>::get(subnet).is_empty());
    assert!(SubnetNodeElectionSlots::<T>::get(subnet).is_empty());
    assert_eq!(TotalSubnetElectableNodes::<T>::get(subnet), 0);
    if rows {
        for id in 1..=nodes {
            let scores = raw_scores::<T>(nodes, id);
            let commitment =
                Network::<T>::matrix_commitment(subnet, epoch, id, &round, &scores, &[27; 32]);
            MatrixCommitments::<T>::insert((subnet, epoch, id), commitment);
            MatrixRows::<T>::insert((subnet, epoch, id), scores);
        }
    }
    FinalSubnetEmissionWeights::<T>::insert(
        epoch + 1,
        DistributionData {
            subnets_emissions: 10_000 * PERCENTAGE_FACTOR_U128,
            subnet_weights: BTreeMap::from([(subnet, PERCENTAGE_FACTOR_U128)]),
        },
    );
    SubnetRewardCapacitor::<T>::insert(subnet, 1_000 * PERCENTAGE_FACTOR_U128);
    frame_system::Pallet::<T>::reset_events();
    Fixture {
        subnet,
        epoch,
        nodes,
    }
}

pub(super) fn advance<T: Config>(f: &Fixture) {
    set_block_to_subnet_slot_epoch::<T>(f.epoch + 1, f.subnet);
    frame_system::Pallet::<T>::reset_events();
}

/// Force reputation writes and the total-loss cap for every admitted node. Perfect
/// zero-only assessments permit accuracy gains while triggering both service penalties.
pub(super) fn reputation_cap<T: Config>(f: &Fixture) {
    let q = PERCENTAGE_FACTOR_U128;
    MatrixRounds::<T>::mutate(f.subnet, f.epoch, |round| {
        let round = round.as_mut().unwrap();
        round.policy.min_weight_decrease_reputation_threshold = q;
        round.policy.reputation_factors.absent_decrease = q / 10;
        round.policy.reputation_factors.below_min_weight_decrease = q / 10;
    });
    let round = MatrixRounds::<T>::get(f.subnet, f.epoch).unwrap();
    for id in 1..=f.nodes {
        SubnetNodeReputation::<T>::insert(f.subnet, id, 4 * q / 5);
        let mut scores = raw_scores::<T>(f.nodes, id);
        scores.iter_mut().for_each(|score| score.score = 0);
        let commitment =
            Network::<T>::matrix_commitment(f.subnet, f.epoch, id, &round, &scores, &[27; 32]);
        MatrixCommitments::<T>::insert((f.subnet, f.epoch, id), commitment);
        MatrixRows::<T>::insert((f.subnet, f.epoch, id), scores);
    }
}

/// Dense, closely agreeing full-width scores exercise the accuracy division for
/// every comparable entry, with nonzero work and reputation gains for every node.
pub(super) fn close_scores<T: Config>(f: &Fixture) {
    let q = PERCENTAGE_FACTOR_U128;
    let round = MatrixRounds::<T>::get(f.subnet, f.epoch).unwrap();
    for id in 1..=f.nodes {
        let mut scores = raw_scores::<T>(f.nodes, id);
        for score in &mut scores {
            score.score = u128::MAX / 2 + score.score % (q / 4);
        }
        let commitment =
            Network::<T>::matrix_commitment(f.subnet, f.epoch, id, &round, &scores, &[27; 32]);
        MatrixCommitments::<T>::insert((f.subnet, f.epoch, id), commitment);
        MatrixRows::<T>::insert((f.subnet, f.epoch, id), scores);
        SubnetNodeReputation::<T>::insert(f.subnet, id, 4 * q / 5);
    }
}

pub(super) fn verify<T: Config>(f: &Fixture, failed_credits: bool) {
    assert_eq!(
        ConsensusRoundSettlementStatus::<T>::get(f.subnet, f.epoch),
        Some(true)
    );
    let result = MatrixResults::<T>::get(f.subnet, f.epoch).unwrap();
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert_eq!(result.nodes.len(), f.nodes as usize);
    assert_eq!(
        result.nodes.values().map(|n| n.weight).sum::<u128>(),
        PERCENTAGE_FACTOR_U128
    );
    let next = MatrixRounds::<T>::get(f.subnet, f.epoch + 1).expect("next snapshot persisted");
    assert_eq!(next.nodes.len(), f.nodes as usize);
    assert_eq!(next.roster_hash, T::Hashing::hash_of(&next.nodes));
    assert!(SubnetNodeQueue::<T>::get(f.subnet).is_empty());
    assert!(SubnetNodeElectionSlots::<T>::get(f.subnet).is_empty());
    assert_eq!(TotalSubnetElectableNodes::<T>::get(f.subnet), 0);
    if failed_credits {
        assert_eq!(
            PendingConsensusOperations::<T>::iter()
                .filter(|(_, op)| matches!(op.operation, ConsensusOperation::NodeReward { .. }))
                .count(),
            f.nodes as usize
        );
    } else {
        assert_eq!(PendingConsensusOperations::<T>::iter().count(), 0);
        for id in 1..=f.nodes {
            assert!(NodeSubnetStake::<T>::get(id, f.subnet) > DEFAULT_SUBNET_NODE_STAKE);
        }
    }
}

/// Maximum successful submission reads: full subnet metadata, previous resume,
/// all other admitted nodes quarantined after the snapshot.
pub(super) fn max_submission_state<T: Config>(f: &Fixture) {
    SubnetsData::<T>::mutate(f.subnet, |subnet| {
        let subnet = subnet.as_mut().unwrap();
        subnet.name = vec![b'n'; T::MaxVectorLength::get() as usize];
        subnet.repo = vec![b'r'; T::MaxUrlLength::get() as usize];
        subnet.description = vec![b'd'; T::MaxVectorLength::get() as usize];
        subnet.misc = vec![b'm'; T::MaxVectorLength::get() as usize];
    });
    let pending: BoundedBTreeSet<u32, T::MaxSubnetNodesUpperBound> =
        (2..=f.nodes).collect::<BTreeSet<_>>().try_into().unwrap();
    PendingAdmittedNodeRemovals::<T>::insert(f.subnet, pending);
    let round = MatrixRounds::<T>::get(f.subnet, f.epoch).unwrap();
    LastNetworkUnpauseBlock::<T>::put(round.start_block - 1);
}

/// Production submission benchmark: maximum snapshot and admitted-removal set. Metadata
/// is separate from SubnetNode, so only the subnet's metadata is read by these calls.
/// Existing rows/commitments for the other scorers populate the submission tries.
pub(super) fn submission<T: Config>(override_hotkey: bool) -> (Fixture, T::AccountId) {
    let f = fixture::<T>(T::MaxMatrixSubnetNodesUpperBound::get(), true);
    // A resumed network has a stored false value, rather than an absent default.
    NetworkPaused::<T>::put(false);
    max_submission_state::<T>(&f);
    // Exercise the longer validator-hotkey lookup unless explicitly benchmarking
    // the override path (which reads a populated optional account instead).
    SubnetNodeIdHotkey::<T>::remove(f.subnet, 1);
    let hotkey = Network::<T>::get_subnet_node_associated_hotkey(f.subnet, 1).unwrap();
    if override_hotkey {
        SubnetNodeIdHotkey::<T>::insert(f.subnet, 1, &hotkey);
    }
    (f, hotkey)
}

/// Actual returned hook charges, independently of benchmark execution timing.
/// Match production RocksDB costs and check its finite 1-second / 16-MiB budget.
#[test]
#[ignore = "opt-in production-ceiling Matrix hook charge report"]
fn matrix_hook_charge_report() {
    use crate::tests::mock::{
        new_test_ext, NetworkMaxMatrixSubnetNodesUpperBound, Test, TestDbWeight,
    };
    use frame_support::weights::constants::RocksDbWeight;

    for case in ["dense", "close_scores", "failed_credits", "reputation_cap"] {
        new_test_ext().execute_with(|| {
            let nodes = NetworkMaxMatrixSubnetNodesUpperBound::get();
            TestDbWeight::set(RocksDbWeight::get());
            let f = fixture::<Test>(nodes, true);
            match case {
                "close_scores" => close_scores::<Test>(&f),
                "failed_credits" => {
                    close_scores::<Test>(&f);
                    TotalStake::<Test>::put(u128::MAX);
                }
                "reputation_cap" => reputation_cap::<Test>(&f),
                _ => (),
            }
            advance::<Test>(&f);
            let charged =
                Network::<Test>::on_initialize(frame_system::Pallet::<Test>::block_number());
            verify::<Test>(&f, case == "failed_credits");
            assert!(SubnetNodeQueue::<Test>::get(f.subnet).is_empty());
            assert_eq!(TotalSubnetNodes::<Test>::get(f.subnet), nodes);
            assert!(charged.all_lte(Weight::from_parts(1_000_000_000_000, 16 * 1024 * 1024)));
            println!(
                "matrix_hook_charge,{case},{nodes},{},{}",
                charged.ref_time(),
                charged.proof_size()
            );
            TestDbWeight::set(frame_support::weights::RuntimeDbWeight { read: 0, write: 0 });
        });
    }
}

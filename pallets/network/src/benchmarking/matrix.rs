//! Matrix submission and capacity fixtures. All setup is outside measured execution.
//! Production submissions use the actual ceiling; capacity research can lift it in isolation.
use super::*;
use sp_runtime::traits::Hash;

pub(super) struct Fixture {
    pub subnet: u32,
    pub epoch: u32,
    pub nodes: u32,
}

pub(super) const SALT: [u8; 32] = [27; 32];

fn raw_score(scorer: u32, target: u32) -> SubnetNodeConsensusData {
    SubnetNodeConsensusData {
        subnet_node_id: target,
        score: u128::from_le_bytes(blake2_128(&(scorer, target).encode())),
    }
}

fn raw_scores<T: Config>(nodes: u32, scorer: u32) -> MatrixScores<T> {
    (1..=nodes)
        .filter(|id| *id != scorer)
        .map(|id| raw_score(scorer, id))
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

// The other physical subnets can be full. Distribute their memberships over this
// round's identities, respecting the per-validator cap. Unlike filling every map
// to 512 independently, this is reachable within the network's total node bound.
fn load_allocation_maps<T: Config>(subnet: u32, first: u32, last: u32, sparse: bool) {
    let nodes = last - first + 1;
    let per_subnet = T::MaxSubnetNodesUpperBound::get();
    let other_subnets = T::MaxPhysicalSubnetsUpperBound::get().saturating_sub(1);
    let external = other_subnets
        .saturating_mul(per_subnet)
        .min(nodes.saturating_mul(T::MaxValidatorNodesUpperBound::get().saturating_sub(1)));
    // Consecutive ranges cover every external subnet before repeating one.
    // A stride of "nodes" would skip keys whenever it shares a factor with
    // the number of other subnets (for example 96 nodes and 15 subnets).
    let mut start = 0;
    for id in first..=last {
        let validator = SubnetNodeValidatorId::<T>::get(subnet, id).unwrap();
        let mut owned = ValidatorSubnetNodes::<T>::get(validator);
        let extra = external / nodes + u32::from(id - first < external % nodes);
        let count = u128::from(extra + 1);
        let base = PERCENTAGE_FACTOR_U128 / count;
        let local = base + PERCENTAGE_FACTOR_U128 % count;
        let redirect = sparse && id > 2;
        let mut weights = BTreeMap::from([((subnet, id), if redirect { 0 } else { local })]);
        for index in start..start + extra {
            let other_subnet = subnet + 1 + index % other_subnets;
            let other_node = 1 + index / other_subnets;
            owned.entry(other_subnet).or_default().insert(other_node);
            let weight = if redirect && index == start {
                base + local
            } else {
                base
            };
            weights.insert((other_subnet, other_node), weight);
        }
        start += extra;
        assert_eq!(weights.values().sum::<u128>(), PERCENTAGE_FACTOR_U128);
        assert_eq!(owned.len() as u32, 1 + extra.min(other_subnets));
        ValidatorSubnetNodes::<T>::insert(validator, owned);
        ValidatorNodeDelegateStakeWeights::<T>::insert(validator, weights);
        TotalValidatorNodes::<T>::insert(validator, count as u32);
    }
}

pub(super) fn nonlinear_voting() -> MatrixVotingParameters {
    MatrixVotingParameters {
        validator_node_count_decay: PERCENTAGE_FACTOR_U128 / 2,
        validator_stake_weight_power: 3 * PERCENTAGE_FACTOR_U128 / 4,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scenario {
    Empty,
    Submission,
    Abstain,
    SingleScorer,
    Dense,
    CloseScores,
    SingleValidator,
    NonlinearVoting,
    ReputationCap,
    SparseStake,
    SparseRows,
    Removals,
    MixedImmunity,
    Replacement,
}

/// Configure ownership, allocations and policy before the pallet freezes its snapshot.
pub(super) fn unopened<T: Config>(nodes: u32, scenario: Scenario) -> Fixture {
    let roster = match scenario {
        Scenario::SingleValidator => BenchmarkRoster::MatrixSingleValidator,
        Scenario::MixedImmunity => BenchmarkRoster::MatrixStaggered,
        _ => BenchmarkRoster::Matrix,
    };
    assert!((3..=T::MaxMatrixSubnetNodesUpperBound::get()).contains(&nodes));
    MaxMatrixSubnetNodes::<T>::put(nodes);
    let subnet = capacity::funded_subnet::<T>(nodes, roster, true, true);
    let data = SubnetsData::<T>::get(subnet).unwrap();
    assert_eq!(data.consensus_mechanism, ConsensusMechanism::Matrix);
    if roster == BenchmarkRoster::MatrixSingleValidator {
        let (coldkey, _) = ensure_validator::<T>(1);
        let count = u128::from(nodes);
        let share = PERCENTAGE_FACTOR_U128 / count;
        let mut updates: Vec<_> = (1..=nodes).map(|id| (subnet, id, share)).collect();
        updates[0].2 += PERCENTAGE_FACTOR_U128 % count;
        assert_ok!(Network::<T>::set_validator_node_delegate_stake_weights(
            RawOrigin::Signed(coldkey).into(),
            updates,
        ));
    } else if scenario != Scenario::Submission {
        // Concentrate external ownership on the candidate for the maximum-size
        // removal and re-registration reads. Other cases load every validator.
        let first = if scenario == Scenario::Replacement {
            nodes
        } else {
            1
        };
        load_allocation_maps::<T>(subnet, first, nodes, scenario == Scenario::SparseStake);
    }

    let q = PERCENTAGE_FACTOR_U128;
    let owner = || RawOrigin::Signed(subnet_owner::<T>(subnet)).into();
    match scenario {
        Scenario::SingleValidator | Scenario::NonlinearVoting => {
            assert_ok!(Network::<T>::owner_set_matrix_voting_parameters(
                owner(),
                subnet,
                nonlinear_voting(),
            ));
        }
        Scenario::ReputationCap => {
            // Even the smallest roster must trigger both service penalties.
            assert_ok!(
                Network::<T>::do_set_max_subnet_node_min_weight_decrease_reputation_threshold(q)
            );
            assert_ok!(
                Network::<T>::owner_update_subnet_node_min_weight_decrease_reputation_threshold(
                    owner(),
                    subnet,
                    q,
                )
            );
            assert_ok!(Network::<T>::owner_update_reputation_factors(
                owner(),
                subnet,
                SubnetReputationFactorUpdates {
                    absent_decrease: Some(q / 10),
                    below_min_weight_decrease: Some(q / 10),
                    ..Default::default()
                },
            ));
        }
        _ => {}
    }
    let age = match scenario {
        Scenario::Removals | Scenario::MixedImmunity => DefaultMatrixNodeImmunityEpochs::get(),
        _ => 0,
    };
    let epoch = data.consensus_eligible_from_subnet_epoch.unwrap() + age;
    set_block_to_subnet_slot_epoch::<T>(epoch, subnet);
    if scenario != Scenario::Submission {
        // Exercise full subnet decoding and the populated resume guard without
        // invalidating this round. Submission profiles configure these separately.
        max_fill_benchmark_subnet_data::<T>(subnet);
        NetworkPaused::<T>::put(false);
        LastNetworkUnpauseBlock::<T>::put(get_current_block_as_u32::<T>() - 1);
    }
    assert!(!MatrixRounds::<T>::contains_key(subnet, epoch));
    Fixture {
        subnet,
        epoch,
        nodes,
    }
}

fn open<T: Config>(nodes: u32, scenario: Scenario) -> (Fixture, MatrixRound<T::Hash>) {
    let Fixture { subnet, epoch, .. } = unopened::<T>(nodes, scenario);
    Network::<T>::open_matrix_round(subnet, epoch);
    let round = MatrixRounds::<T>::get(subnet, epoch).expect("Matrix round opens");
    assert_eq!(round.nodes.len(), nodes as usize);
    let expired = match scenario {
        Scenario::Removals => nodes,
        Scenario::MixedImmunity => (nodes / 2).max(MinSubnetNodes::<T>::get()),
        _ => 0,
    };
    assert!(round.immune_nodes.iter().copied().eq(expired + 1..=nodes));
    assert_eq!(round.stake.weights.len(), nodes as usize);
    for (&id, &weight) in &round.stake.weights {
        assert_eq!(weight > 0, scenario != Scenario::SparseStake || id <= 2);
    }
    if scenario == Scenario::SingleValidator {
        assert!(round.nodes.iter().all(|node| node.validator_id == 1));
    }
    if matches!(
        scenario,
        Scenario::SingleValidator | Scenario::NonlinearVoting
    ) {
        assert_eq!(round.voting, nonlinear_voting());
    }
    assert_eq!(round.roster_hash, T::Hashing::hash_of(&round.nodes));
    assert!(SubnetNodeQueue::<T>::get(subnet).is_empty());
    assert!(SubnetNodeElectionSlots::<T>::get(subnet).is_empty());
    assert_eq!(TotalSubnetElectableNodes::<T>::get(subnet), 0);
    assert!(PendingAdmittedNodeRemovals::<T>::get(subnet).is_empty());
    (
        Fixture {
            subnet,
            epoch,
            nodes,
        },
        round,
    )
}

fn scores_for<T: Config>(scenario: Scenario, nodes: u32, id: u32) -> MatrixScores<T> {
    match scenario {
        Scenario::Abstain => MatrixScores::<T>::default(),
        Scenario::SparseRows => {
            // Generate only the two cyclic neighbors, in canonical target order.
            let a = id % nodes + 1;
            let b = a % nodes + 1;
            vec![raw_score(id, a.min(b)), raw_score(id, a.max(b))]
                .try_into()
                .unwrap()
        }
        Scenario::ReputationCap => (1..=nodes)
            .filter(|&target| target != id)
            .map(|subnet_node_id| SubnetNodeConsensusData {
                subnet_node_id,
                score: 0,
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
        Scenario::Replacement => {
            // The last node receives no assessment and has the unique lowest weight.
            raw_scores::<T>(nodes - 1, id)
        }
        Scenario::Dense | Scenario::SparseStake | Scenario::SingleScorer => {
            raw_scores::<T>(nodes, id)
        }
        Scenario::Empty | Scenario::Submission => unreachable!("no settlement rows"),
        _ => {
            let mut scores = raw_scores::<T>(nodes, id);
            for score in &mut scores {
                score.score = u128::MAX / 2 + score.score % (PERCENTAGE_FACTOR_U128 / 4);
            }
            scores
        }
    }
}

pub(super) fn fixture<T: Config>(nodes: u32, scenario: Scenario) -> Fixture {
    let (f, round) = open::<T>(nodes, scenario);
    let Fixture { subnet, epoch, .. } = f;
    let scorers = match scenario {
        Scenario::Empty => 0,
        Scenario::SingleScorer => 1,
        _ => nodes,
    };
    let reputation = match scenario {
        Scenario::Removals | Scenario::MixedImmunity => Some(
            round
                .policy
                .min_subnet_node_reputation
                .checked_sub(1)
                .unwrap(),
        ),
        Scenario::ReputationCap
        | Scenario::CloseScores
        | Scenario::NonlinearVoting
        | Scenario::SingleValidator => Some(4 * PERCENTAGE_FACTOR_U128 / 5),
        _ => None,
    };
    for id in 1..=scorers {
        let scores = scores_for::<T>(scenario, nodes, id);
        if let Some(rep) = reputation {
            SubnetNodeReputation::<T>::insert(subnet, id, rep);
        }
        let commitment = Network::<T>::matrix_commitment(subnet, epoch, id, &round, &scores, &SALT);
        MatrixCommitments::<T>::insert((subnet, epoch, id), commitment);
        MatrixRows::<T>::insert((subnet, epoch, id), scores);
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
    f
}

pub(super) fn advance<T: Config>(f: &Fixture) {
    set_block_to_subnet_slot_epoch::<T>(f.epoch + 1, f.subnet);
    frame_system::Pallet::<T>::reset_events();
}

pub(super) fn verify_removals<T: Config>(f: &Fixture, expired: u32) {
    let result = MatrixResults::<T>::get(f.subnet, f.epoch).unwrap();
    assert_eq!(result.outcome, MatrixOutcome::Accepted);
    assert_eq!(result.revealed_nodes, f.nodes);
    assert_eq!(
        ConsensusRoundSettlementStatus::<T>::get(f.subnet, f.epoch),
        Some(true)
    );
    let pending = PendingAdmittedNodeRemovals::<T>::get(f.subnet);
    assert!(pending.iter().copied().eq(1..=expired));
    assert_eq!(TotalAdmittedSubnetNodes::<T>::get(f.subnet), f.nodes);
    for id in 1..=f.nodes {
        let stake = NodeSubnetStake::<T>::get(id, f.subnet);
        if id <= expired {
            assert_eq!(stake, DEFAULT_SUBNET_NODE_STAKE);
        } else {
            assert!(stake > DEFAULT_SUBNET_NODE_STAKE);
        }
    }
    let next = MatrixRounds::<T>::get(f.subnet, f.epoch + 1);
    if f.nodes - expired < MinSubnetNodes::<T>::get() {
        assert!(next.is_none());
    } else {
        let next = next.expect("protected cohort can open a round");
        assert!(next
            .nodes
            .iter()
            .map(|node| node.id)
            .eq(expired + 1..=f.nodes));
        assert!(next.immune_nodes.iter().copied().eq(expired + 1..=f.nodes));
    }
}

pub(super) fn verify<T: Config>(f: &Fixture, failed_credits: bool) {
    verify_settlement::<T>(f, failed_credits);
    let next = MatrixRounds::<T>::get(f.subnet, f.epoch + 1).expect("next snapshot persisted");
    assert_eq!(next.nodes.len(), f.nodes as usize);
    assert_eq!(next.roster_hash, T::Hashing::hash_of(&next.nodes));
    assert!(SubnetNodeQueue::<T>::get(f.subnet).is_empty());
    assert!(SubnetNodeElectionSlots::<T>::get(f.subnet).is_empty());
    assert_eq!(TotalSubnetElectableNodes::<T>::get(f.subnet), 0);
}

pub(super) fn verify_settlement<T: Config>(f: &Fixture, failed_credits: bool) {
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

/// Populate the current settings and a frozen round before timing an update.
pub(super) fn policy_fixture<T: Config>() -> (Fixture, MatrixRound<T::Hash>) {
    let (f, round) = open::<T>(3, Scenario::Submission);
    max_fill_benchmark_subnet_data::<T>(f.subnet);
    NetworkPaused::<T>::put(false);
    MatrixConfig::<T>::put(DefaultMatrixConfig::<T>::get());
    MatrixVotingLimits::<T>::put(MatrixVotingBounds::default());
    MatrixReputationLimits::<T>::put(MatrixReputationBounds::default());
    SubnetMatrixReputation::<T>::insert(f.subnet, MatrixReputation::default());
    SubnetMatrixVotingParameters::<T>::insert(f.subnet, MatrixVotingParameters::default());
    SubnetMatrixNodeImmunityEpochs::<T>::insert(f.subnet, DefaultMatrixNodeImmunityEpochs::get());
    (f, round)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Commit,
    RepeatCommit,
    Reveal,
    RepeatReveal,
    MissingCommit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SubmissionState {
    Ordinary,
    Loaded,
    Override,
}

pub(super) struct Submission<T: Config> {
    pub subnet: u32,
    pub epoch: u32,
    pub hotkey: T::AccountId,
    pub commitment: T::Hash,
    pub scores: MatrixScores<T>,
}

/// The last committer sees commitments alone. The last revealer sees all other
/// dense rows. In either phase the measured caller has node ID 1.
pub(super) fn submission<T: Config>(
    nodes: u32,
    phase: Phase,
    state: SubmissionState,
) -> Submission<T> {
    let (Fixture { subnet, epoch, .. }, round) = open::<T>(nodes, Scenario::Submission);
    let mut hotkey = Network::<T>::get_subnet_node_associated_hotkey(subnet, 1).unwrap();
    if state == SubmissionState::Override {
        let coldkey = Network::<T>::get_subnet_node_associated_coldkey(subnet, 1).unwrap();
        let override_key = get_account::<T>("matrix-override", 1);
        assert_ne!(hotkey, override_key);
        assert_ok!(Network::<T>::update_node_hotkey(
            RawOrigin::Signed(coldkey).into(),
            subnet,
            1,
            Some(override_key.clone()),
        ));
        hotkey = override_key;
    }
    let reveal = matches!(
        phase,
        Phase::Reveal | Phase::RepeatReveal | Phase::MissingCommit
    );
    let scores = raw_scores::<T>(nodes, 1);
    let commitment = Network::<T>::matrix_commitment(subnet, epoch, 1, &round, &scores, &SALT);
    if !matches!(phase, Phase::Commit | Phase::MissingCommit) {
        MatrixCommitments::<T>::insert((subnet, epoch, 1), commitment);
    }
    if reveal {
        frame_system::Pallet::<T>::set_block_number(round.reveal_block.into());
    }
    if phase == Phase::RepeatReveal {
        MatrixRows::<T>::insert((subnet, epoch, 1), &scores);
    }
    for id in 2..=nodes {
        // An abstention commitment has the same encoded size as a dense commitment.
        let row = if reveal {
            raw_scores::<T>(nodes, id)
        } else {
            MatrixScores::<T>::default()
        };
        let hash = Network::<T>::matrix_commitment(subnet, epoch, id, &round, &row, &SALT);
        MatrixCommitments::<T>::insert((subnet, epoch, id), hash);
        if reveal {
            MatrixRows::<T>::insert((subnet, epoch, id), row);
        }
    }
    if state != SubmissionState::Ordinary {
        NetworkPaused::<T>::put(false);
        max_fill_benchmark_subnet_data::<T>(subnet);
        let pending: BoundedBTreeSet<u32, T::MaxSubnetNodesUpperBound> =
            (2..=nodes).collect::<BTreeSet<_>>().try_into().unwrap();
        PendingAdmittedNodeRemovals::<T>::insert(subnet, pending);
        LastNetworkUnpauseBlock::<T>::put(round.start_block - 1);
    }
    frame_system::Pallet::<T>::reset_events();
    Submission {
        subnet,
        epoch,
        hotkey,
        commitment,
        scores,
    }
}

/// A cancelled round and a round without scores both retain the allocation.
/// Only valid, unscored rounds have per-node zero-weight results.
pub(super) fn verify_retained<T: Config>(f: &Fixture, outcome: MatrixOutcome) {
    assert_eq!(
        ConsensusRoundSettlementStatus::<T>::get(f.subnet, f.epoch),
        Some(true)
    );
    let result = MatrixResults::<T>::get(f.subnet, f.epoch).unwrap();
    assert_eq!(result.outcome, outcome);
    assert_eq!(result.revealed_nodes, 0);
    assert_eq!(result.revealed_weight, 0);
    let expected = if outcome == MatrixOutcome::Cancelled {
        0
    } else {
        f.nodes as usize
    };
    assert_eq!(result.nodes.len(), expected);
    assert!(result
        .nodes
        .values()
        .all(|node| node.weight == 0 && !node.has_received_assessment));
    assert_eq!(
        SubnetRewardCapacitor::<T>::get(f.subnet),
        11_000 * PERCENTAGE_FACTOR_U128
    );
    for id in 1..=f.nodes {
        assert_eq!(
            SubnetNodeReputation::<T>::get(f.subnet, id),
            Some(PERCENTAGE_FACTOR_U128 / 2)
        );
        assert_eq!(
            NodeSubnetStake::<T>::get(id, f.subnet),
            DEFAULT_SUBNET_NODE_STAKE
        );
    }
    let next = MatrixRounds::<T>::get(f.subnet, f.epoch + 1).unwrap();
    assert_eq!(next.nodes.len(), f.nodes as usize);
}

#[test]
fn submission_fixtures_follow_commit_and_reveal_windows() {
    use crate::tests::mock::{new_test_ext, Test};
    for (phase, commitments, rows) in [
        (Phase::Commit, 3, 0),
        (Phase::RepeatCommit, 4, 0),
        (Phase::Reveal, 4, 3),
        (Phase::RepeatReveal, 4, 4),
        (Phase::MissingCommit, 3, 3),
    ] {
        new_test_ext().execute_with(|| {
            let s = submission::<Test>(4, phase, SubmissionState::Loaded);
            let key = (s.subnet, s.epoch);
            let round = MatrixRounds::<Test>::get(s.subnet, s.epoch).unwrap();
            let block = get_current_block_as_u32::<Test>();
            assert_eq!(
                block,
                if rows == 0 {
                    round.start_block
                } else {
                    round.reveal_block
                }
            );
            assert_eq!(
                MatrixCommitments::<Test>::iter_prefix(key).count(),
                commitments
            );
            assert_eq!(MatrixRows::<Test>::iter_prefix(key).count(), rows);
            for (id, row) in MatrixRows::<Test>::iter_prefix(key) {
                assert_eq!(row.len(), 3);
                assert!(round.valid_scores(id, &row));
                assert_eq!(
                    MatrixCommitments::<Test>::get((s.subnet, s.epoch, id)),
                    Some(Network::<Test>::matrix_commitment(
                        s.subnet, s.epoch, id, &round, &row, &SALT
                    ))
                );
            }
        });
    }
}

#[test]
fn sparse_rows_match_the_two_sorted_cyclic_neighbors() {
    use crate::tests::mock::Test;
    for nodes in [3, 4, 65, 128] {
        for id in 1..=nodes {
            let mut dense = raw_scores::<Test>(nodes, id);
            dense.retain(|s| {
                s.subnet_node_id == id % nodes + 1 || s.subnet_node_id == (id + 1) % nodes + 1
            });
            assert_eq!(scores_for::<Test>(Scenario::SparseRows, nodes, id), dense);
        }
    }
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

    for (case, scenario) in [
        ("dense", Scenario::Dense),
        ("close_scores", Scenario::CloseScores),
        ("failed_credits", Scenario::CloseScores),
        ("reputation_cap", Scenario::ReputationCap),
        ("single_validator", Scenario::SingleValidator),
        ("nonlinear_voting", Scenario::NonlinearVoting),
    ] {
        new_test_ext().execute_with(|| {
            let nodes = NetworkMaxMatrixSubnetNodesUpperBound::get();
            TestDbWeight::set(RocksDbWeight::get());
            let f = fixture::<Test>(nodes, scenario);
            if case == "failed_credits" {
                TotalStake::<Test>::put(u128::MAX);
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
